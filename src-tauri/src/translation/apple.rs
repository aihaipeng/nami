use tokio::time::Instant;

use super::text::{self, ChunkBudget, ProtectionMode};
use super::{
    run_target_pipeline_with_units, translate_targets, EngineProfile, Language, TranslationResult,
    APPLE_TRANSLATION_BUDGET,
};

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
use super::{BatchError, SegmentResult};
#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
use crate::model::LanguageDetection;
#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
use serde::Deserialize;

pub(super) const UNAVAILABLE: &str = "Apple Translate is available on macOS 15 or later.";
#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
const FAILED: &str = "Apple Translate failed. Try again.";

pub(super) const PROFILE: EngineProfile = EngineProfile {
    protection: ProtectionMode::PlainText,
    timeout_budget: APPLE_TRANSLATION_BUDGET,
    uses_http_client: false,
};

// Baseline 21 languages supported by macOS 15+ and the `lowLatency` on-device NMT strategy.
const BASELINE_LANGUAGES: &[Language] = &[
    Language {
        code: "ar",
        name: "Arabic",
        source: true,
        target: true,
    },
    Language {
        code: "zh-CN",
        name: "Chinese (Simplified)",
        source: true,
        target: true,
    },
    Language {
        code: "zh-TW",
        name: "Chinese (Traditional)",
        source: true,
        target: true,
    },
    Language {
        code: "nl",
        name: "Dutch",
        source: true,
        target: true,
    },
    Language {
        code: "en",
        name: "English",
        source: true,
        target: true,
    },
    Language {
        code: "en-GB",
        name: "English (UK)",
        source: true,
        target: true,
    },
    Language {
        code: "fr",
        name: "French",
        source: true,
        target: true,
    },
    Language {
        code: "de",
        name: "German",
        source: true,
        target: true,
    },
    Language {
        code: "hi",
        name: "Hindi",
        source: true,
        target: true,
    },
    Language {
        code: "id",
        name: "Indonesian",
        source: true,
        target: true,
    },
    Language {
        code: "it",
        name: "Italian",
        source: true,
        target: true,
    },
    Language {
        code: "ja",
        name: "Japanese",
        source: true,
        target: true,
    },
    Language {
        code: "ko",
        name: "Korean",
        source: true,
        target: true,
    },
    Language {
        code: "pl",
        name: "Polish",
        source: true,
        target: true,
    },
    Language {
        code: "pt",
        name: "Portuguese (Brazil)",
        source: true,
        target: true,
    },
    Language {
        code: "ru",
        name: "Russian",
        source: true,
        target: true,
    },
    Language {
        code: "es",
        name: "Spanish",
        source: true,
        target: true,
    },
    Language {
        code: "th",
        name: "Thai",
        source: true,
        target: true,
    },
    Language {
        code: "tr",
        name: "Turkish",
        source: true,
        target: true,
    },
    Language {
        code: "uk",
        name: "Ukrainian",
        source: true,
        target: true,
    },
    Language {
        code: "vi",
        name: "Vietnamese",
        source: true,
        target: true,
    },
];

// Curated 31-entry catalog covering all 25 base languages and materially distinct regional
// variants supported by macOS 26.4+ `highFidelity` (dynamically filtered by runtime availability).
const ALL_LANGUAGES: &[Language] = &[
    Language {
        code: "ar",
        name: "Arabic",
        source: true,
        target: true,
    },
    Language {
        code: "zh-HK",
        name: "Chinese (Hong Kong)",
        source: true,
        target: true,
    },
    Language {
        code: "zh-CN",
        name: "Chinese (Simplified)",
        source: true,
        target: true,
    },
    Language {
        code: "zh-TW",
        name: "Chinese (Traditional)",
        source: true,
        target: true,
    },
    Language {
        code: "da",
        name: "Danish",
        source: true,
        target: true,
    },
    Language {
        code: "nl",
        name: "Dutch",
        source: true,
        target: true,
    },
    Language {
        code: "en",
        name: "English",
        source: true,
        target: true,
    },
    Language {
        code: "en-GB",
        name: "English (UK)",
        source: true,
        target: true,
    },
    Language {
        code: "fi",
        name: "Finnish",
        source: true,
        target: true,
    },
    Language {
        code: "fr",
        name: "French",
        source: true,
        target: true,
    },
    Language {
        code: "fr-CA",
        name: "French (Canada)",
        source: true,
        target: true,
    },
    Language {
        code: "de",
        name: "German",
        source: true,
        target: true,
    },
    Language {
        code: "he",
        name: "Hebrew",
        source: true,
        target: true,
    },
    Language {
        code: "hi",
        name: "Hindi",
        source: true,
        target: true,
    },
    Language {
        code: "id",
        name: "Indonesian",
        source: true,
        target: true,
    },
    Language {
        code: "it",
        name: "Italian",
        source: true,
        target: true,
    },
    Language {
        code: "ja",
        name: "Japanese",
        source: true,
        target: true,
    },
    Language {
        code: "ko",
        name: "Korean",
        source: true,
        target: true,
    },
    Language {
        code: "ms",
        name: "Malay",
        source: true,
        target: true,
    },
    Language {
        code: "nb",
        name: "Norwegian",
        source: true,
        target: true,
    },
    Language {
        code: "pl",
        name: "Polish",
        source: true,
        target: true,
    },
    Language {
        code: "pt",
        name: "Portuguese (Brazil)",
        source: true,
        target: true,
    },
    Language {
        code: "pt-PT",
        name: "Portuguese (Portugal)",
        source: true,
        target: true,
    },
    Language {
        code: "ru",
        name: "Russian",
        source: true,
        target: true,
    },
    Language {
        code: "es",
        name: "Spanish",
        source: true,
        target: true,
    },
    Language {
        code: "es-MX",
        name: "Spanish (Mexico)",
        source: true,
        target: true,
    },
    Language {
        code: "sv",
        name: "Swedish",
        source: true,
        target: true,
    },
    Language {
        code: "th",
        name: "Thai",
        source: true,
        target: true,
    },
    Language {
        code: "tr",
        name: "Turkish",
        source: true,
        target: true,
    },
    Language {
        code: "uk",
        name: "Ukrainian",
        source: true,
        target: true,
    },
    Language {
        code: "vi",
        name: "Vietnamese",
        source: true,
        target: true,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppleStrategy {
    HighFidelity,
    LowLatency,
}

impl AppleStrategy {
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::HighFidelity => "high_fidelity",
            Self::LowLatency => "low_latency",
        }
    }

    pub(super) const fn chunk_budget(self) -> ChunkBudget {
        match self {
            // Keep highFidelity (Apple Intelligence) chunks short so output never hits silent
            // middle-content compression (~2,000 CJK output cap) or exceeds local latency targets.
            Self::HighFidelity => ChunkBudget {
                max_units_per_batch: 16,
                max_utf16_per_segment: 1_500,
                max_utf16_per_batch: 3_000,
                max_utf8_bytes_per_segment: None,
                max_utf8_bytes_per_batch: None,
                max_cjk_per_segment: Some(600),
            },
            // lowLatency (Core ML NMT) scales linearly past 100,000 chars with ~10x throughput.
            Self::LowLatency => ChunkBudget {
                max_units_per_batch: 64,
                max_utf16_per_segment: 5_000,
                max_utf16_per_batch: 20_000,
                max_utf8_bytes_per_segment: None,
                max_utf8_bytes_per_batch: None,
                max_cjk_per_segment: None,
            },
        }
    }
}

pub fn baseline_languages() -> &'static [Language] {
    BASELINE_LANGUAGES
}

pub fn all_known_languages() -> &'static [Language] {
    ALL_LANGUAGES
}

fn is_baseline_language(code: &str) -> bool {
    BASELINE_LANGUAGES.iter().any(|lang| lang.code == code)
}

pub(super) fn choose_strategy(
    source: &str,
    target: &str,
    total_utf16: usize,
    cjk_chars: usize,
    translatable_units: usize,
) -> AppleStrategy {
    let in_low_latency_set =
        (source == "auto" || is_baseline_language(source)) && is_baseline_language(target);
    if in_low_latency_set && (total_utf16 > 1_800 || cjk_chars > 800 || translatable_units > 20) {
        AppleStrategy::LowLatency
    } else {
        AppleStrategy::HighFidelity
    }
}

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
pub(super) fn filter_supported_languages(raw_identifiers: &[String]) -> Vec<Language> {
    let normalized: std::collections::HashSet<String> = raw_identifiers
        .iter()
        .map(|code| normalize_language(code))
        .collect();
    if normalized.is_empty() {
        return Vec::new();
    }
    ALL_LANGUAGES
        .iter()
        .filter(|lang| normalized.contains(lang.code))
        .map(|lang| Language {
            code: lang.code,
            name: lang.name,
            source: lang.source,
            target: lang.target,
        })
        .collect()
}

pub fn languages() -> &'static [Language] {
    native::languages()
}

pub fn warm_runtime_languages() {
    native::warm_runtime_languages();
}

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
pub(super) fn language_code(code: &str) -> &str {
    match code {
        "auto" => "auto",
        "zh-CN" => "zh-Hans",
        "zh-TW" => "zh-Hant",
        "zh-HK" => "zh-HK",
        "ar" => "ar-AE",
        other => other,
    }
}

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
pub(super) fn normalize_language(code: &str) -> String {
    let trimmed = code.trim();
    let lower = trimmed.to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "zh" | "zh-hans" | "zh-cn" | "zh-chs" | "zh-hans-cn" => "zh-CN",
        "zh-hk" | "zh-hant-hk" | "zh-mo" | "zh-hant-mo" => "zh-HK",
        "zh-hant" | "zh-tw" | "zh-hant-tw" | "zh-cht" => "zh-TW",
        "ar" | "ar-ae" => "ar",
        "en-gb" => "en-GB",
        "en" | "en-us" => "en",
        "pt" | "pt-br" => "pt",
        "pt-pt" => "pt-PT",
        "fr-ca" => "fr-CA",
        "es-mx" => "es-MX",
        "iw" | "he" => "he",
        "no" | "nb" => "nb",
        other => other,
    };
    if let Some(language) = ALL_LANGUAGES
        .iter()
        .find(|language| language.code.eq_ignore_ascii_case(canonical))
    {
        return language.code.to_string();
    }
    if let Some((primary, _)) = canonical.split_once('-') {
        if let Some(language) = ALL_LANGUAGES
            .iter()
            .find(|language| language.code.eq_ignore_ascii_case(primary))
        {
            return language.code.to_string();
        }
    }
    trimmed.to_string()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
struct BridgeItem {
    text: String,
    detected_language: Option<String>,
    score: Option<f64>,
}

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
#[derive(Deserialize)]
struct BridgeResponse {
    ok: bool,
    items: Option<Vec<BridgeItem>>,
    error: Option<String>,
    code: Option<String>,
}

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
pub(super) fn parse(
    json: &str,
    count: usize,
    source: &str,
) -> Result<Vec<SegmentResult>, BatchError> {
    let malformed =
        || BatchError::retryable("The translation service returned an invalid response.");
    let response: BridgeResponse = serde_json::from_str(json).map_err(|_| malformed())?;
    if !response.ok {
        if response.code.as_deref() == Some("cancelled") {
            return Err(BatchError::permanent("cancelled"));
        }
        let message = response
            .error
            .filter(|message| !message.trim().is_empty())
            .unwrap_or_else(|| FAILED.into());
        let retryable = matches!(
            message.as_str(),
            FAILED
                | "Apple Translate returned an incomplete result. Try again."
                | "Apple Translate returned an unreadable response."
        );
        return Err(if retryable {
            BatchError::retryable(message)
        } else {
            BatchError::permanent(message)
        });
    }
    let items = response
        .items
        .filter(|items| items.len() == count)
        .ok_or_else(malformed)?;
    items
        .into_iter()
        .map(|item| {
            let detection = if source == "auto" {
                let raw = item
                    .detected_language
                    .as_deref()
                    .map(str::trim)
                    .filter(|code| !code.is_empty())
                    .ok_or_else(malformed)?;
                let score = match item.score {
                    None => None,
                    Some(value) if (0.0..=1.0).contains(&value) => Some(value),
                    Some(_) => return Err(malformed()),
                };
                Some(LanguageDetection {
                    raw_language: raw.to_string(),
                    language: normalize_language(raw),
                    score,
                })
            } else {
                None
            };
            Ok(SegmentResult {
                text: item.text,
                detection,
            })
        })
        .collect()
}

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
const RUNTIME_PROBE_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
struct WarmLanguageProbe {
    runtime: std::sync::OnceLock<&'static [Language]>,
    warm_started: std::sync::atomic::AtomicBool,
    cooldown_until: std::sync::Mutex<Option<std::time::Instant>>,
    cooldown: std::time::Duration,
}

#[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
impl WarmLanguageProbe {
    const fn new(cooldown: std::time::Duration) -> Self {
        Self {
            runtime: std::sync::OnceLock::new(),
            warm_started: std::sync::atomic::AtomicBool::new(false),
            cooldown_until: std::sync::Mutex::new(None),
            cooldown,
        }
    }

    fn begin_warm(&self, now: std::time::Instant) -> bool {
        if self.runtime.get().is_some() {
            return false;
        }
        let mut cooldown_guard = crate::lock_or_recover(&self.cooldown_until);
        if cooldown_guard.is_some_and(|until| now < until) {
            return false;
        }
        if self
            .warm_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return false;
        }
        *cooldown_guard = None;
        true
    }

    fn finish_failed(&self, now: std::time::Instant) {
        let mut cooldown_guard = crate::lock_or_recover(&self.cooldown_until);
        *cooldown_guard = Some(now + self.cooldown);
        drop(cooldown_guard);
        self.warm_started
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    fn apply_probe_json(&self, json: Option<&str>, now: std::time::Instant) -> bool {
        let filtered = json
            .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
            .map(|codes| filter_supported_languages(&codes))
            .unwrap_or_default();
        if filtered.is_empty() {
            self.finish_failed(now);
            return false;
        }
        let leaked: &'static [Language] = Box::leak(filtered.into_boxed_slice());
        let _ = self.runtime.set(leaked);
        *crate::lock_or_recover(&self.cooldown_until) = None;
        self.warm_started
            .store(false, std::sync::atomic::Ordering::SeqCst);
        true
    }

    fn languages_with(&self, available: bool, spawn_probe: impl FnOnce()) -> &'static [Language] {
        if let Some(langs) = self.runtime.get() {
            return langs;
        }
        if !available {
            return BASELINE_LANGUAGES;
        }
        spawn_probe();
        self.runtime.get().copied().unwrap_or(BASELINE_LANGUAGES)
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod native {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;
    use tokio::sync::oneshot;

    use super::{language_code, parse, AppleStrategy, WarmLanguageProbe, RUNTIME_PROBE_COOLDOWN};
    use crate::translation::{BatchError, Language, SegmentResult};

    static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);
    static RUNTIME_PROBE: WarmLanguageProbe = WarmLanguageProbe::new(RUNTIME_PROBE_COOLDOWN);

    extern "C" {
        fn nami_apple_translation_available() -> bool;
        fn nami_apple_translation_cancel(request_id: u64);
        fn nami_apple_translation_supported_languages(
            callback: extern "C" fn(*mut c_void, *const c_char),
            context: *mut c_void,
        );
        fn nami_apple_translation_translate(
            request_id: u64,
            texts_json: *const c_char,
            source: *const c_char,
            target: *const c_char,
            strategy: *const c_char,
            callback: extern "C" fn(*mut c_void, *const c_char),
            context: *mut c_void,
        );
    }

    extern "C" fn supported_languages_callback(context: *mut c_void, response_json: *const c_char) {
        if context.is_null() {
            return;
        }
        let sender = unsafe { Box::from_raw(context as *mut mpsc::Sender<String>) };
        let payload = if response_json.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(response_json) }
                .to_string_lossy()
                .into_owned()
        };
        let _ = sender.send(payload);
    }

    extern "C" fn translate_callback(context: *mut c_void, response_json: *const c_char) {
        if context.is_null() {
            return;
        }
        let sender = unsafe { Box::from_raw(context as *mut oneshot::Sender<String>) };
        let payload = if response_json.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(response_json) }
                .to_string_lossy()
                .into_owned()
        };
        let _ = sender.send(payload);
    }

    struct CancelGuard {
        request_id: u64,
        completed: bool,
    }

    impl Drop for CancelGuard {
        fn drop(&mut self) {
            if !self.completed {
                unsafe {
                    nami_apple_translation_cancel(self.request_id);
                }
            }
        }
    }

    pub fn is_available() -> bool {
        unsafe { nami_apple_translation_available() }
    }

    pub fn warm_runtime_languages() {
        if !is_available() || !RUNTIME_PROBE.begin_warm(std::time::Instant::now()) {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("nami-apple-langs".into())
            .spawn(move || {
                let (tx, rx) = mpsc::channel::<String>();
                let context = Box::into_raw(Box::new(tx)) as *mut c_void;
                unsafe {
                    nami_apple_translation_supported_languages(
                        supported_languages_callback,
                        context,
                    );
                }
                let payload = rx.recv_timeout(Duration::from_secs(2)).ok();
                RUNTIME_PROBE.apply_probe_json(payload.as_deref(), std::time::Instant::now());
            });
        if spawned.is_err() {
            RUNTIME_PROBE.finish_failed(std::time::Instant::now());
        }
    }

    pub fn languages() -> &'static [Language] {
        RUNTIME_PROBE.languages_with(is_available(), warm_runtime_languages)
    }

    pub async fn translate_batch(
        texts: &[&str],
        source: &str,
        target: &str,
        strategy: AppleStrategy,
    ) -> Result<Vec<SegmentResult>, BatchError> {
        if !is_available() {
            return Err(BatchError::permanent(super::UNAVAILABLE));
        }
        let encoded_texts = serde_json::to_string(texts)
            .map_err(|_| BatchError::permanent("Unable to encode Apple Translate input."))?;
        let texts_c = CString::new(encoded_texts)
            .map_err(|_| BatchError::permanent("Unable to encode Apple Translate input."))?;
        let source_c = CString::new(language_code(source))
            .map_err(|_| BatchError::permanent("Invalid source language for Apple Translate."))?;
        let target_c = CString::new(language_code(target))
            .map_err(|_| BatchError::permanent("Invalid target language for Apple Translate."))?;
        let strategy_c = CString::new(strategy.as_str())
            .map_err(|_| BatchError::permanent("Invalid Apple Translate strategy."))?;

        let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel::<String>();
        let context = Box::into_raw(Box::new(tx)) as *mut c_void;
        let mut guard = CancelGuard {
            request_id,
            completed: false,
        };

        unsafe {
            nami_apple_translation_translate(
                request_id,
                texts_c.as_ptr(),
                source_c.as_ptr(),
                target_c.as_ptr(),
                strategy_c.as_ptr(),
                translate_callback,
                context,
            );
        }

        let payload = rx.await.map_err(|_| BatchError::retryable(super::FAILED))?;
        guard.completed = true;
        parse(&payload, texts.len(), source)
    }
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
mod native {
    use super::{AppleStrategy, BASELINE_LANGUAGES};
    use crate::translation::{BatchError, Language, SegmentResult};

    pub fn is_available() -> bool {
        false
    }

    pub fn warm_runtime_languages() {}

    pub fn languages() -> &'static [Language] {
        BASELINE_LANGUAGES
    }

    pub async fn translate_batch(
        _texts: &[&str],
        _source: &str,
        _target: &str,
        _strategy: AppleStrategy,
    ) -> Result<Vec<SegmentResult>, BatchError> {
        Err(BatchError::permanent(super::UNAVAILABLE))
    }
}

pub fn is_available() -> bool {
    native::is_available()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn translate(
    input: &str,
    base_units: &[text::Unit<'_>],
    source: &str,
    targets: &[String],
    deadline: Instant,
    retry_limit: usize,
    table: Option<text::TableLayout>,
) -> TranslationResult {
    let translatable_units = base_units.iter().filter(|unit| unit.translate).count();
    let total_utf16: usize = base_units
        .iter()
        .filter(|unit| unit.translate)
        .map(|unit| unit.prepared.encode_utf16().count())
        .sum();
    let cjk_chars: usize = base_units
        .iter()
        .filter(|unit| unit.translate)
        .map(|unit| text::count_cjk_chars(unit.original))
        .sum();

    translate_targets(source, targets.len(), |index| {
        let target = targets[index].as_str();
        let strategy = choose_strategy(source, target, total_utf16, cjk_chars, translatable_units);
        let budget = strategy.chunk_budget();
        let units = text::units_for_budget_from_base(base_units, PROFILE.protection, budget);
        let ctx = (source, target, strategy);
        async move {
            run_target_pipeline_with_units(
                input,
                units.as_ref(),
                source,
                PROFILE.protection,
                budget,
                0,
                deadline,
                retry_limit,
                table,
                &ctx,
                |&(source, target, strategy), active| {
                    Box::pin(native::translate_batch(active, source, target, strategy))
                },
            )
            .await
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalogs_contain_unique_round_trippable_apple_languages() {
        assert_eq!(baseline_languages().len(), 21);
        assert_eq!(all_known_languages().len(), 31);
        let mut codes = std::collections::HashSet::new();
        for language in all_known_languages() {
            assert!(codes.insert(language.code), "duplicate {}", language.code);
            assert!(language.source && language.target);
            assert!(!language.name.is_empty());
            assert_eq!(
                normalize_language(language_code(language.code)),
                language.code
            );
        }
        for baseline in baseline_languages() {
            assert!(
                codes.contains(baseline.code),
                "missing baseline {}",
                baseline.code
            );
        }
        assert_eq!(language_code("auto"), "auto");
        assert_eq!(language_code("zh-CN"), "zh-Hans");
        assert_eq!(language_code("zh-TW"), "zh-Hant");
        assert_eq!(language_code("zh-HK"), "zh-HK");
        assert_eq!(language_code("ar"), "ar-AE");
        assert_eq!(normalize_language("zh"), "zh-CN");
        assert_eq!(normalize_language("zh-TW"), "zh-TW");
        assert_eq!(normalize_language("zh-HK"), "zh-HK");
        assert_eq!(normalize_language("zh-Hant-HK"), "zh-HK");
        assert_eq!(normalize_language("ar-AE"), "ar");
        assert_eq!(normalize_language("en-GB"), "en-GB");
        assert_eq!(normalize_language("en-US"), "en");
        assert_eq!(normalize_language("pt-BR"), "pt");
        assert_eq!(normalize_language("pt-PT"), "pt-PT");
        assert_eq!(normalize_language("fr-CA"), "fr-CA");
        assert_eq!(normalize_language("es-MX"), "es-MX");
        assert_eq!(normalize_language("iw"), "he");
        assert_eq!(normalize_language("no"), "nb");
    }

    #[test]
    fn runtime_language_filtering_matches_baseline_and_extended_os_sets() {
        let legacy_os: Vec<String> = [
            "ar-AE", "de", "en", "en-GB", "es", "fr", "hi", "id", "it", "ja", "ko", "nl", "pl",
            "pt", "ru", "th", "tr", "uk", "vi", "zh", "zh-TW",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let legacy_filtered = filter_supported_languages(&legacy_os);
        assert_eq!(legacy_filtered.len(), 21);

        let modern_os: Vec<String> = [
            "ar-AE", "ar-SA", "da", "de", "de-AT", "de-CH", "en", "en-AU", "en-CA", "en-GB",
            "en-IE", "en-IN", "en-NZ", "en-SG", "en-ZA", "es", "es-CL", "es-MX", "es-US", "fi",
            "fr", "fr-BE", "fr-CA", "fr-CH", "he", "hi", "id", "it", "it-CH", "ja", "ko", "ms",
            "nb", "nl", "nl-BE", "pl", "pt", "pt-PT", "ru", "sv", "th", "tr", "uk", "vi", "zh",
            "zh-HK", "zh-TW",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let modern_filtered = filter_supported_languages(&modern_os);
        assert_eq!(modern_filtered.len(), 31);
        for extra in [
            "da", "fi", "he", "ms", "nb", "sv", "zh-HK", "pt-PT", "fr-CA", "es-MX",
        ] {
            assert!(
                modern_filtered.iter().any(|lang| lang.code == extra),
                "missing {extra}"
            );
        }
    }

    #[test]
    fn adaptive_strategy_routes_long_baseline_pairs_to_low_latency_and_new_langs_to_high_fidelity()
    {
        // Daily short text -> HighFidelity
        assert_eq!(
            choose_strategy("auto", "zh-CN", 200, 0, 2),
            AppleStrategy::HighFidelity
        );
        // Long text in 21 baseline languages -> LowLatency
        assert_eq!(
            choose_strategy("en", "zh-CN", 2_500, 0, 5),
            AppleStrategy::LowLatency
        );
        assert_eq!(
            choose_strategy("zh-CN", "en", 1_000, 900, 4),
            AppleStrategy::LowLatency
        );
        assert_eq!(
            choose_strategy("auto", "ja", 800, 0, 25),
            AppleStrategy::LowLatency
        );
        // Extended language (da, zh-HK, pt-PT) -> ALWAYS HighFidelity even for long text
        assert_eq!(
            choose_strategy("en", "da", 5_000, 0, 40),
            AppleStrategy::HighFidelity
        );
        assert_eq!(
            choose_strategy("da", "zh-CN", 5_000, 0, 40),
            AppleStrategy::HighFidelity
        );
        assert_eq!(
            choose_strategy("en", "zh-HK", 5_000, 0, 40),
            AppleStrategy::HighFidelity
        );
    }

    #[test]
    fn parses_auto_and_manual_apple_bridge_responses() {
        let auto_payload = json!({
            "ok": true,
            "items": [
                {"text": "你好", "detectedLanguage": "en", "score": 0.95},
                {"text": "Hello", "detectedLanguage": "zh", "score": null}
            ]
        })
        .to_string();
        let rows = parse(&auto_payload, 2, "auto").unwrap();
        assert_eq!(rows[0].text, "你好");
        let first = rows[0].detection.as_ref().unwrap();
        assert_eq!(first.raw_language, "en");
        assert_eq!(first.language, "en");
        assert_eq!(first.score, Some(0.95));
        let second = rows[1].detection.as_ref().unwrap();
        assert_eq!(second.raw_language, "zh");
        assert_eq!(second.language, "zh-CN");
        assert_eq!(second.score, None);

        let manual_payload = json!({
            "ok": true,
            "items": [{"text": "世界", "detectedLanguage": null, "score": null}]
        })
        .to_string();
        let manual = parse(&manual_payload, 1, "en").unwrap();
        assert_eq!(manual[0].text, "世界");
        assert!(manual[0].detection.is_none());
    }

    #[test]
    fn maps_bridge_errors_and_rejects_malformed_payloads() {
        let not_installed = json!({
            "ok": false,
            "error": "Apple Translate language pack is not downloaded.",
            "code": "not_installed"
        })
        .to_string();
        let err = parse(&not_installed, 1, "auto").err().unwrap();
        assert!(!err.retry);
        assert!(err.message.contains("language pack"));

        let cancelled = json!({
            "ok": false,
            "error": "cancelled",
            "code": "cancelled"
        })
        .to_string();
        let err = parse(&cancelled, 1, "auto").err().unwrap();
        assert_eq!(err.message, "cancelled");

        assert!(parse("not-json", 1, "auto").is_err());
        assert!(parse(r#"{"ok":true,"items":[]}"#, 1, "auto").is_err());
        assert!(parse(
            r#"{"ok":true,"items":[{"text":"A","detectedLanguage":"en","score":1.5}]}"#,
            1,
            "auto"
        )
        .is_err());
    }

    #[test]
    fn languages_probe_is_non_blocking_while_background_probe_is_pending() {
        let probe = WarmLanguageProbe::new(RUNTIME_PROBE_COOLDOWN);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let t0 = std::time::Instant::now();
        let handle = std::thread::spawn({
            let start = t0;
            move || {
                // Simulate a slow OS probe without blocking `languages_with`.
                let _ = rx.recv_timeout(std::time::Duration::from_millis(500));
                let _ = start;
            }
        });
        let call_start = std::time::Instant::now();
        let mut spawn_calls = 0usize;
        let langs = probe.languages_with(true, || {
            if probe.begin_warm(std::time::Instant::now()) {
                spawn_calls += 1;
            }
        });
        let elapsed = call_start.elapsed();
        assert_eq!(langs.len(), BASELINE_LANGUAGES.len());
        assert_eq!(spawn_calls, 1);
        assert!(
            elapsed < std::time::Duration::from_millis(50),
            "languages() must not block waiting on background probe (took {:?})",
            elapsed
        );
        // Concurrent call while probe is still in-flight does not spawn again and stays non-blocking.
        let langs2 = probe.languages_with(true, || {
            if probe.begin_warm(std::time::Instant::now()) {
                spawn_calls += 1;
            }
        });
        assert_eq!(langs2.len(), BASELINE_LANGUAGES.len());
        assert_eq!(spawn_calls, 1);

        let _ = tx.send(());
        handle.join().unwrap();

        assert!(probe.apply_probe_json(
            Some(r#"["ar-AE","da","de","en","en-GB","es","fr","hi","id","it","ja","ko","nl","pl","pt","ru","th","tr","uk","vi","zh","zh-HK","zh-TW"]"#),
            std::time::Instant::now()
        ));
        let updated = probe.languages_with(true, || unreachable!("runtime already cached"));
        assert!(updated.iter().any(|lang| lang.code == "da"));
        assert!(updated.iter().any(|lang| lang.code == "zh-HK"));
    }

    #[test]
    fn warm_probe_resets_after_failure_and_retries_after_cooldown() {
        use std::sync::atomic::Ordering;

        assert_eq!(RUNTIME_PROBE_COOLDOWN, std::time::Duration::from_secs(30));
        let cooldown = std::time::Duration::from_millis(50);
        let probe = WarmLanguageProbe::new(cooldown);
        let t0 = std::time::Instant::now();

        // Timeout / missing payload resets warm_started to false and starts cooldown.
        assert!(probe.begin_warm(t0));
        assert!(probe.warm_started.load(Ordering::SeqCst));
        assert!(!probe.begin_warm(t0));
        assert!(!probe.apply_probe_json(None, t0));
        assert!(!probe.warm_started.load(Ordering::SeqCst));

        // During cooldown, calls do not hot-loop.
        assert!(!probe.begin_warm(t0 + std::time::Duration::from_millis(10)));

        // After cooldown expires, empty/malformed payload resets again cleanly.
        let t1 = t0 + std::time::Duration::from_millis(60);
        assert!(probe.begin_warm(t1));
        assert!(!probe.apply_probe_json(Some("[]"), t1));
        assert!(!probe.warm_started.load(Ordering::SeqCst));
        assert!(!probe.begin_warm(t1 + std::time::Duration::from_millis(10)));

        // After second cooldown, valid payload populates runtime languages.
        let t2 = t1 + std::time::Duration::from_millis(60);
        assert!(probe.begin_warm(t2));
        assert!(probe.apply_probe_json(Some(r#"["en","ja","zh-HK"]"#), t2));
        assert!(!probe.warm_started.load(Ordering::SeqCst));
        assert!(!probe.begin_warm(t2 + std::time::Duration::from_secs(60)));
        let langs = probe.languages_with(true, || unreachable!("runtime already cached"));
        assert_eq!(langs.len(), 3);
        assert!(langs.iter().any(|lang| lang.code == "zh-HK"));
    }
}
