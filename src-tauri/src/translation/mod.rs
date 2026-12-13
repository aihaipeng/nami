use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};

use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::Instant;

pub mod apple;
pub mod edge;
pub mod google;
mod preferences;
mod text;

pub use preferences::{
    configured_proxy, proxy_contains_credentials, reusable_results, PreferencePatch, Preferences,
    ProxyScopes, TranslationResultItem,
};
pub use text::{validate_table_input, TableFormat, TableLayout, TableTranslationInput};

pub const STRATEGY_VERSION: u32 = 1;
pub const TRANSLATION_BUDGET: Duration = Duration::from_secs(20);
pub const APPLE_TRANSLATION_BUDGET: Duration = Duration::from_secs(60);

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const CONTEXT_REFINEMENT_BUDGET: Duration = Duration::from_secs(4);
const MAX_CACHED_CLIENTS: usize = 2;
const TRANSLATION_TIMEOUT: &str = "The translation request timed out. Try again.";
pub const ALL_ENGINES_FAILED: &str = "All translation services failed.";
pub const TRANSLATION_RETRY_LIMIT: usize = 3;
const TRANSLATION_RETRY_DELAY: Duration = Duration::from_millis(300);
const PROXY_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONCURRENT_PROXY_PROBES: usize = 6;
const LINK_PREVIEW_PROBE_URL: &str = "https://www.google.com/generate_204";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProxyProbeScope {
    Microsoft,
    Google,
    LinkPreview,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyProbeResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
}

impl ProxyProbeResult {
    const FAILED: Self = Self {
        ok: false,
        latency_ms: None,
    };
}

fn proxy_probe_semaphore() -> &'static Semaphore {
    static SEMAPHORE: OnceLock<Semaphore> = OnceLock::new();
    SEMAPHORE.get_or_init(|| Semaphore::new(MAX_CONCURRENT_PROXY_PROBES))
}

async fn run_probe_request(client: &Client, scope: ProxyProbeScope) -> bool {
    match scope {
        ProxyProbeScope::Microsoft => {
            let Ok(response) = edge::request_multi(client, &["hi"], "en", &["zh-CN"])
                .send()
                .await
            else {
                return false;
            };
            let Ok(data) = response_bytes(response).await else {
                return false;
            };
            edge::parse_multi(&data, 1, "en", &["zh-CN"]).is_ok_and(|parsed| {
                parsed
                    .columns
                    .first()
                    .and_then(|col| col.first())
                    .is_some_and(|text| !text.trim().is_empty())
            })
        }
        ProxyProbeScope::Google => {
            let Ok(response) = google::request(client, &["hi"], "en", "zh-CN").send().await else {
                return false;
            };
            let Ok(data) = response_bytes(response).await else {
                return false;
            };
            google::parse(&data, 1, "en")
                .is_ok_and(|rows| rows.first().is_some_and(|row| !row.text.trim().is_empty()))
        }
        ProxyProbeScope::LinkPreview => {
            let Ok(response) = client.get(LINK_PREVIEW_PROBE_URL).send().await else {
                return false;
            };
            response.status() == reqwest::StatusCode::NO_CONTENT
        }
    }
}

pub async fn probe_proxy(scope: ProxyProbeScope, proxy_url: &str) -> ProxyProbeResult {
    let Ok(Some(proxy)) = configured_proxy(proxy_url, true) else {
        return ProxyProbeResult::FAILED;
    };
    let Ok(client) = Client::builder()
        .user_agent("Nami/0.1")
        .connect_timeout(PROXY_PROBE_TIMEOUT)
        .timeout(PROXY_PROBE_TIMEOUT)
        .pool_max_idle_per_host(0)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .proxy(proxy)
        .build()
    else {
        return ProxyProbeResult::FAILED;
    };
    let Ok(Ok(_permit)) =
        tokio::time::timeout(PROXY_PROBE_TIMEOUT, proxy_probe_semaphore().acquire()).await
    else {
        return ProxyProbeResult::FAILED;
    };
    let started = std::time::Instant::now();
    let ok = tokio::time::timeout(PROXY_PROBE_TIMEOUT, run_probe_request(&client, scope))
        .await
        .unwrap_or(false);
    if ok {
        let latency_ms = u64::try_from(started.elapsed().as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        ProxyProbeResult {
            ok: true,
            latency_ms: Some(latency_ms),
        }
    } else {
        ProxyProbeResult::FAILED
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineId {
    Edge,
    Google,
    Apple,
}

impl EngineId {
    pub fn parse(engine: &str) -> Option<Self> {
        match engine {
            "edge" => Some(Self::Edge),
            "google" => Some(Self::Google),
            "apple" => Some(Self::Apple),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Edge => "edge",
            Self::Google => "google",
            Self::Apple => "apple",
        }
    }

    pub const fn fallback_chain(self) -> [Self; 3] {
        match self {
            Self::Edge => [Self::Edge, Self::Google, Self::Apple],
            Self::Google => [Self::Google, Self::Edge, Self::Apple],
            Self::Apple => [Self::Apple, Self::Edge, Self::Google],
        }
    }

    const fn profile(self) -> EngineProfile {
        match self {
            Self::Edge => edge::PROFILE,
            Self::Google => google::PROFILE,
            Self::Apple => apple::PROFILE,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct EngineProfile {
    protection: text::ProtectionMode,
    timeout_budget: Duration,
    uses_http_client: bool,
}

#[derive(Serialize)]
pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    pub source: bool,
    pub target: bool,
}

struct SegmentResult {
    text: String,
    detection: Option<crate::model::LanguageDetection>,
}

pub struct TranslationResult {
    pub translations: Vec<String>,
    pub errors: Vec<Option<String>>,
    pub source_language: String,
    pub detections: Vec<crate::model::LanguageDetection>,
}

pub struct ResolvedTranslationBatch {
    pub translations: Vec<String>,
    pub errors: Vec<Option<String>>,
    pub engines: Vec<String>,
    pub source_language: String,
    pub detections: Vec<crate::model::LanguageDetection>,
}

type BatchTranslation = Vec<SegmentResult>;
type BatchFuture<'a> =
    Pin<Box<dyn Future<Output = Result<BatchTranslation, BatchError>> + Send + 'a>>;
type TranslatedColumn = (String, Vec<crate::model::LanguageDetection>);

#[derive(Debug)]
struct BatchError {
    message: String,
    retry: bool,
    stop_fallback_split: bool,
}

impl BatchError {
    fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retry: false,
            stop_fallback_split: false,
        }
    }

    #[cfg(any(test, all(target_os = "macos", not(feature = "portable-ui"))))]
    fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retry: true,
            stop_fallback_split: false,
        }
    }
}

pub fn warm_runtime_capabilities() {
    apple::warm_runtime_languages();
}

pub fn apple_available() -> bool {
    apple::is_available()
}

pub fn budget_for_engine(engine: &str) -> Duration {
    EngineId::parse(engine)
        .map(|id| id.profile().timeout_budget)
        .unwrap_or(TRANSLATION_BUDGET)
}

pub fn languages(engine: &str) -> &'static [Language] {
    match EngineId::parse(engine) {
        Some(EngineId::Apple) => apple::languages(),
        Some(EngineId::Google) => google::languages(),
        Some(EngineId::Edge) => edge::languages(),
        None => &[],
    }
}

fn supports_language(engine: &str, code: &str, source: bool) -> bool {
    languages(engine).iter().any(|language| {
        language.code == code
            && if source {
                language.source
            } else {
                language.target
            }
    })
}

fn known_language(code: &str, source: bool) -> bool {
    let check = |list: &[Language]| {
        list.iter().any(|language| {
            language.code == code
                && if source {
                    language.source
                } else {
                    language.target
                }
        })
    };
    check(google::languages()) || check(edge::languages()) || check(apple::all_known_languages())
}

pub fn engine_available(engine: &str) -> bool {
    !languages(engine).is_empty() && (engine != "apple" || apple_available())
}

struct Lines<'a> {
    texts: Vec<&'a str>,
    #[cfg(test)]
    endings: Vec<&'a str>,
}

fn split_lines(text: &str) -> Lines<'_> {
    let bytes = text.as_bytes();
    let mut texts = Vec::new();
    #[cfg(test)]
    let mut endings = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\r' || bytes[index] == b'\n' {
            let end = index;
            index += 1;
            if bytes[end] == b'\r' && bytes.get(index) == Some(&b'\n') {
                index += 1;
            }
            texts.push(&text[start..end]);
            #[cfg(test)]
            endings.push(&text[end..index]);
            start = index;
        } else {
            index += 1;
        }
    }
    texts.push(&text[start..]);
    #[cfg(test)]
    endings.push("");
    Lines {
        texts,
        #[cfg(test)]
        endings,
    }
}

pub fn validate_text(text: &str) -> Result<(), String> {
    if text.encode_utf16().count() > 100_000 {
        return Err("Text exceeds 100,000 UTF-16 characters.".into());
    }
    let lines = split_lines(text);
    if lines.texts.len() > 2_000 {
        return Err("Text exceeds 2,000 lines.".into());
    }
    Ok(())
}

pub fn validate_options(engine: &str, source: &str, targets: &[String]) -> Result<(), String> {
    if !engine_available(engine) {
        return Err(if engine == "apple" {
            apple::UNAVAILABLE.into()
        } else {
            "Choose a supported translation engine.".into()
        });
    }
    if source != "auto" && !supports_language(engine, source, true) {
        return Err("Choose a supported source language.".into());
    }
    if !(1..=2).contains(&targets.len())
        || targets
            .iter()
            .any(|target| !supports_language(engine, target, false))
    {
        return Err("Choose one or two supported target languages.".into());
    }
    Ok(())
}

pub fn validate_options_with_fallback(
    engine: &str,
    source: &str,
    targets: &[String],
    auto_fallback: bool,
) -> Result<(), String> {
    if !auto_fallback {
        return validate_options(engine, source, targets);
    }
    let Some(primary) = EngineId::parse(engine) else {
        return Err("Choose a supported translation engine.".into());
    };
    if !(1..=2).contains(&targets.len()) {
        return Err("Choose one or two supported target languages.".into());
    }
    let chain = primary.fallback_chain();
    let all_supported = targets.iter().all(|target| {
        chain.iter().any(|candidate| {
            validate_options(candidate.as_str(), source, std::slice::from_ref(target)).is_ok()
        })
    });
    if all_supported {
        Ok(())
    } else {
        validate_options(engine, source, targets)
    }
}

fn matched_language(codes: &[Option<String>]) -> Option<String> {
    let mut language: Option<&str> = None;
    for code in codes
        .iter()
        .flatten()
        .filter(|code| !matches!(code.as_str(), "auto" | "und"))
    {
        match language {
            None => language = Some(code),
            Some(previous) if previous != code => return Some("mul".into()),
            _ => {}
        }
    }
    language.map(str::to_string)
}

fn passthrough_result(input: &str, source: &str, targets_len: usize) -> TranslationResult {
    TranslationResult {
        translations: (0..targets_len).map(|_| input.to_string()).collect(),
        errors: vec![None; targets_len],
        source_language: if source == "auto" {
            "und".into()
        } else {
            source.into()
        },
        detections: Vec::new(),
    }
}

fn network_error(error: reqwest::Error) -> BatchError {
    BatchError {
        message: if error.is_timeout() {
            TRANSLATION_TIMEOUT.into()
        } else {
            "Unable to connect to the translation service. Check your network.".into()
        },
        retry: error.is_timeout() || error.is_connect() || error.is_body() || error.is_request(),
        stop_fallback_split: true,
    }
}

fn status_error(code: u16) -> Option<BatchError> {
    let message = match code {
        200..=299 => return None,
        429 => "Too many translation requests. Try again later.".into(),
        401 | 403 => "The translation service is temporarily unavailable.".into(),
        _ => format!("The translation service request failed (HTTP {code}). Try again."),
    };
    Some(BatchError {
        message,
        retry: matches!(code, 408 | 500..=599),
        stop_fallback_split: matches!(code, 401 | 403 | 408 | 429 | 500..=599),
    })
}

async fn response_bytes(mut response: Response) -> Result<Vec<u8>, BatchError> {
    if let Some(error) = status_error(response.status().as_u16()) {
        return Err(error);
    }
    let oversized =
        || BatchError::permanent("The translation response exceeds the supported size.");
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(oversized());
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if chunk.len() > MAX_RESPONSE_BYTES - data.len() {
            return Err(oversized());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

async fn with_translation_retries<T, F: Future<Output = Result<T, BatchError>>>(
    deadline: Instant,
    delay: Duration,
    retry_limit: usize,
    mut operation: impl FnMut() -> F,
) -> Result<T, String> {
    tokio::time::timeout_at(deadline, async {
        let mut retries_left = retry_limit;
        loop {
            if Instant::now() >= deadline {
                return Err(TRANSLATION_TIMEOUT.into());
            }
            match operation().await {
                Ok(value) => return Ok(value),
                Err(error) if !error.retry || retries_left == 0 => {
                    return Err(error.message);
                }
                Err(_) => {
                    retries_left -= 1;
                    tokio::time::sleep(delay).await;
                }
            }
        }
    })
    .await
    .map_err(|_| TRANSLATION_TIMEOUT.to_owned())?
}

type ClientCacheEntry = ((bool, String), Client);

fn translation_client_cache() -> &'static Mutex<Vec<ClientCacheEntry>> {
    static CACHE: OnceLock<Mutex<Vec<ClientCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn translation_client(proxy_url: &str, proxy_enabled: bool) -> Result<Client, String> {
    let key = (
        proxy_enabled,
        if proxy_enabled {
            proxy_url.trim().to_string()
        } else {
            String::new()
        },
    );
    {
        let mut cache = crate::lock_or_recover(translation_client_cache());
        if let Some(pos) = cache.iter().position(|(cached_key, _)| *cached_key == key) {
            let entry = cache.remove(pos);
            let client = entry.1.clone();
            cache.push(entry);
            return Ok(client);
        }
    }
    let mut builder = Client::builder()
        .user_agent("Nami/0.1")
        .timeout(Duration::from_secs(8))
        .pool_max_idle_per_host(2)
        .pool_idle_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy();
    if let Some(proxy) = configured_proxy(proxy_url, proxy_enabled)? {
        builder = builder.proxy(proxy);
    }
    let client = builder
        .build()
        .map_err(|_| "Unable to initialize the translation service.".to_owned())?;
    let mut cache = crate::lock_or_recover(translation_client_cache());
    if let Some(pos) = cache.iter().position(|(cached_key, _)| *cached_key == key) {
        let entry = cache.remove(pos);
        let existing = entry.1.clone();
        cache.push(entry);
        return Ok(existing);
    }
    if cache.len() >= MAX_CACHED_CLIENTS {
        cache.remove(0);
    }
    cache.push((key, client.clone()));
    Ok(client)
}

pub fn clear_idle_clients() {
    crate::lock_or_recover(translation_client_cache()).clear();
}

fn slice_byte_range(input: &str, part: &str) -> std::ops::Range<usize> {
    let base = input.as_ptr() as usize;
    let start_addr = part.as_ptr() as usize;
    let input_end_addr = base + input.len();
    debug_assert!(
        start_addr >= base && start_addr.saturating_add(part.len()) <= input_end_addr,
        "slice must fall within input bounds"
    );
    let start = start_addr.saturating_sub(base).min(input.len());
    let end = start.saturating_add(part.len()).min(input.len());
    start..end
}

fn context_groups<'a>(
    input: &'a str,
    units: &[text::Unit<'a>],
    detections: &[Option<crate::model::LanguageDetection>],
    mode: text::ProtectionMode,
    budget: text::ChunkBudget,
) -> Vec<(text::Unit<'a>, std::ops::Range<usize>)> {
    let mut groups = Vec::new();
    let mut cursor = 0;
    for line in text::units_with_mode(input, false, mode)
        .into_iter()
        .filter(|unit| unit.translate)
    {
        let line_range = slice_byte_range(input, line.original);
        while cursor < units.len()
            && slice_byte_range(input, units[cursor].original).start < line_range.start
        {
            cursor += 1;
        }
        let first = cursor;
        while cursor < units.len()
            && slice_byte_range(input, units[cursor].original).start < line_range.end
        {
            cursor += 1;
        }
        if !text::unit_within_budget(&line, budget) {
            continue;
        }
        let range = first..cursor;
        let mut language: Option<&str> = None;
        let mut count = 0;
        let same_language = range
            .clone()
            .filter(|index| units[*index].translate)
            .all(|index| {
                let Some(detection) = detections[index].as_ref() else {
                    return false;
                };
                if detection.score == Some(0.0)
                    || matches!(detection.language.as_str(), "auto" | "und")
                {
                    return false;
                }
                count += 1;
                match language {
                    Some(previous) => previous == detection.language,
                    None => {
                        language = Some(&detection.language);
                        true
                    }
                }
            });
        if same_language && count > 1 {
            groups.push((line, range));
        }
    }
    groups
}

async fn translate_targets<F>(
    source: &str,
    count: usize,
    target: impl Fn(usize) -> F,
) -> TranslationResult
where
    F: Future<Output = Result<TranslatedColumn, String>>,
{
    let first = target(0);
    let columns = if count == 2 {
        let (first, second) = tokio::join!(first, target(1));
        vec![first, second]
    } else {
        vec![first.await]
    };
    collect_columns(source, columns)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
async fn run_target_pipeline<C, F>(
    input: &str,
    source: &str,
    mode: text::ProtectionMode,
    budget: text::ChunkBudget,
    envelope_overhead_bytes: usize,
    deadline: Instant,
    retry_limit: usize,
    ctx: &C,
    fetch: F,
) -> Result<TranslatedColumn, String>
where
    F: for<'a> Fn(&'a C, &'a [&'a str]) -> BatchFuture<'a>,
{
    let units = text::units_for_budget(input, source == "auto", mode, budget);
    run_target_pipeline_with_units(
        input,
        &units,
        source,
        mode,
        budget,
        envelope_overhead_bytes,
        deadline,
        retry_limit,
        None,
        ctx,
        fetch,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_target_pipeline_with_units<C, F>(
    input: &str,
    units: &[text::Unit<'_>],
    source: &str,
    mode: text::ProtectionMode,
    budget: text::ChunkBudget,
    envelope_overhead_bytes: usize,
    deadline: Instant,
    retry_limit: usize,
    table: Option<text::TableLayout>,
    ctx: &C,
    fetch: F,
) -> Result<TranslatedColumn, String>
where
    F: for<'a> Fn(&'a C, &'a [&'a str]) -> BatchFuture<'a>,
{
    let prepared: Vec<&str> = units
        .iter()
        .map(|unit| {
            if unit.translate {
                unit.prepared.as_str()
            } else {
                ""
            }
        })
        .collect();
    let batch_plan = text::plan_batches(&prepared, budget, envelope_overhead_bytes);
    if batch_plan.is_empty() {
        return Ok((input.to_string(), Vec::new()));
    }
    let mut target_detections = vec![None; units.len()];
    let mut translated_units: Vec<String> =
        units.iter().map(|unit| unit.original.to_string()).collect();
    for batch in &batch_plan {
        let active: Vec<&str> = batch.iter().map(|index| prepared[*index]).collect();
        let translated =
            with_translation_retries(deadline, TRANSLATION_RETRY_DELAY, retry_limit, || {
                fetch(ctx, &active)
            })
            .await?;
        for (index, result) in batch.iter().zip(translated) {
            translated_units[*index] = units[*index].restore(&result.text)?;
            target_detections[*index] = result.detection;
        }
    }
    'context: {
        if source != "auto" || table.is_some() {
            break 'context;
        }
        let groups = context_groups(input, units, &target_detections, mode, budget);
        let group_prepared: Vec<&str> = groups
            .iter()
            .map(|(unit, _)| unit.prepared.as_str())
            .collect();
        let context_deadline = deadline.min(Instant::now() + CONTEXT_REFINEMENT_BUDGET);
        let mut replacements = Vec::with_capacity(groups.len());
        for batch in text::plan_batches(&group_prepared, budget, envelope_overhead_bytes) {
            let active: Vec<&str> = batch.iter().map(|index| group_prepared[*index]).collect();
            let Ok(contextual) = with_translation_retries(
                context_deadline,
                TRANSLATION_RETRY_DELAY,
                retry_limit,
                || fetch(ctx, &active),
            )
            .await
            else {
                break 'context;
            };
            for (index, result) in batch.iter().zip(contextual) {
                let (unit, range) = &groups[*index];
                let Ok(restored) = unit.restore(&result.text) else {
                    break 'context;
                };
                replacements.push((range, restored, result.detection));
            }
        }
        for (range, restored, detection) in replacements {
            for index in range.clone() {
                translated_units[index].clear();
                target_detections[index] = None;
            }
            translated_units[range.start] = restored;
            target_detections[range.start] = detection;
        }
    }
    Ok((
        text::assemble_translated_units(units, &translated_units, table),
        target_detections.into_iter().flatten().collect(),
    ))
}

fn collect_columns(
    source: &str,
    columns: Vec<Result<TranslatedColumn, String>>,
) -> TranslationResult {
    let mut translations = Vec::with_capacity(columns.len());
    let mut errors = Vec::with_capacity(columns.len());
    let mut detections = None;
    for column in columns {
        match column {
            Ok((text, detected)) => {
                translations.push(text);
                errors.push(None);
                detections.get_or_insert(detected);
            }
            Err(error) => {
                translations.push(String::new());
                errors.push(Some(error));
            }
        }
    }
    let detections = detections.unwrap_or_default();
    let resolved = if source == "auto" {
        matched_language(
            &detections
                .iter()
                .map(|value| Some(value.language.clone()))
                .collect::<Vec<_>>(),
        )
        .unwrap_or_else(|| "und".into())
    } else {
        source.to_string()
    };
    TranslationResult {
        translations,
        errors,
        source_language: resolved,
        detections,
    }
}

pub async fn translate(
    engine: &str,
    input: &str,
    source: &str,
    targets: &[String],
    proxy_url: &str,
    proxy_enabled: bool,
) -> Result<TranslationResult, String> {
    let budget = budget_for_engine(engine);
    translate_with_policy(
        engine,
        input,
        source,
        targets,
        proxy_url,
        proxy_enabled,
        Instant::now() + budget,
        TRANSLATION_RETRY_LIMIT,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn translate_with_policy(
    engine: &str,
    input: &str,
    source: &str,
    targets: &[String],
    proxy_url: &str,
    proxy_enabled: bool,
    deadline: Instant,
    retry_limit: usize,
) -> Result<TranslationResult, String> {
    translate_with_policy_and_table(
        engine,
        input,
        source,
        targets,
        proxy_url,
        proxy_enabled,
        deadline,
        retry_limit,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn translate_with_policy_and_table(
    engine: &str,
    input: &str,
    source: &str,
    targets: &[String],
    proxy_url: &str,
    proxy_enabled: bool,
    deadline: Instant,
    retry_limit: usize,
    table: Option<&TableTranslationInput>,
) -> Result<TranslationResult, String> {
    validate_text(input)?;
    validate_options(engine, source, targets)?;
    let id = EngineId::parse(engine)
        .ok_or_else(|| "Choose a supported translation engine.".to_string())?;
    let profile = id.profile();
    let (table_layout, base_units) = if let Some(table_input) = table {
        let layout = validate_table_input(table_input)?;
        let units = text::table_units_with_mode(&table_input.rows, profile.protection);
        (Some(layout), units)
    } else {
        (
            None,
            text::units_with_mode(input, source == "auto", profile.protection),
        )
    };
    if !base_units.iter().any(|unit| unit.translate) {
        return Ok(passthrough_result(input, source, targets.len()));
    }
    let client = profile
        .uses_http_client
        .then(|| translation_client(proxy_url, proxy_enabled))
        .transpose()?;
    Ok(match id {
        EngineId::Edge => {
            edge::translate(
                client.as_ref().unwrap(),
                input,
                &base_units,
                source,
                targets,
                deadline,
                retry_limit,
                table_layout,
            )
            .await
        }
        EngineId::Google => {
            google::translate(
                client.as_ref().unwrap(),
                input,
                &base_units,
                source,
                targets,
                deadline,
                retry_limit,
                table_layout,
            )
            .await
        }
        EngineId::Apple => {
            apple::translate(
                input,
                &base_units,
                source,
                targets,
                deadline,
                retry_limit,
                table_layout,
            )
            .await
        }
    })
}

/// Unified translation gateway supporting optional 3-engine auto-fallback:
/// - `edge` -> `google` -> `apple`
/// - `google` -> `edge` -> `apple`
/// - `apple` -> `edge` -> `google`
///
/// When `auto_fallback` is false, only `primary_engine` is executed.
pub async fn translate_with_fallback<F, Fut>(
    primary_engine: &str,
    source: &str,
    missing: &[String],
    auto_fallback: bool,
    mut execute: F,
) -> Result<ResolvedTranslationBatch, String>
where
    F: FnMut(&str, &[String]) -> Fut,
    Fut: Future<Output = Result<TranslationResult, String>>,
{
    if !auto_fallback {
        let primary = execute(primary_engine, missing).await;
        let (translations, errors, source_language, detections) = match primary {
            Ok(result) => (
                result.translations,
                result.errors,
                result.source_language,
                result.detections,
            ),
            Err(error) if error == "cancelled" => return Err(error),
            Err(error) => (
                vec![String::new(); missing.len()],
                vec![Some(error); missing.len()],
                source.to_string(),
                Vec::new(),
            ),
        };
        return Ok(ResolvedTranslationBatch {
            translations,
            errors,
            engines: vec![primary_engine.to_string(); missing.len()],
            source_language,
            detections,
        });
    }
    let chain = EngineId::parse(primary_engine).map(EngineId::fallback_chain);
    let mut translations = vec![String::new(); missing.len()];
    let mut errors: Vec<Option<String>> = vec![Some(ALL_ENGINES_FAILED.to_string()); missing.len()];
    let mut engines = vec![primary_engine.to_string(); missing.len()];
    let mut source_language = source.to_string();
    let mut detections = Vec::new();
    for candidate in chain.into_iter().flatten().map(EngineId::as_str) {
        let failed_indices: Vec<usize> = errors
            .iter()
            .enumerate()
            .filter_map(|(index, error)| error.as_ref().map(|_| index))
            .filter(|&index| {
                validate_options(candidate, source, std::slice::from_ref(&missing[index])).is_ok()
            })
            .collect();
        if failed_indices.is_empty() {
            continue;
        }
        let failed_targets: Vec<String> = failed_indices
            .iter()
            .map(|&index| missing[index].clone())
            .collect();
        match execute(candidate, &failed_targets).await {
            Ok(result) => {
                let mut any_succeeded = false;
                for (slot_index, (text, error)) in failed_indices
                    .into_iter()
                    .zip(result.translations.into_iter().zip(result.errors))
                {
                    if error.is_none() {
                        any_succeeded = true;
                        translations[slot_index] = text;
                        errors[slot_index] = None;
                        engines[slot_index] = candidate.to_string();
                    }
                }
                if any_succeeded {
                    if detections.is_empty() && !result.detections.is_empty() {
                        detections = result.detections;
                    }
                    if (source_language == source || source_language == "auto")
                        && !result.source_language.is_empty()
                        && result.source_language != "auto"
                    {
                        source_language = result.source_language;
                    }
                }
            }
            Err(error) if error == "cancelled" => return Err(error),
            Err(_) => {}
        }
        if errors.iter().all(Option::is_none) {
            break;
        }
    }
    Ok(ResolvedTranslationBatch {
        translations,
        errors,
        engines,
        source_language,
        detections,
    })
}

#[cfg(test)]
fn join_lines(translations: &[String], endings: &[&str]) -> String {
    let mut result = String::new();
    for (translation, ending) in translations.iter().zip(endings) {
        result.push_str(translation);
        result.push_str(ending);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_utf16_lines_allows_long_single_lines_and_checks_catalog() {
        assert!(validate_text(&"😀".repeat(2_500)).is_ok());
        // Single lines above 5,000 UTF-16 are now allowed and soft-chunked per engine.
        assert!(validate_text(&"😀".repeat(2_501)).is_ok());
        assert!(validate_text(&"x".repeat(50_000)).is_ok());
        assert!(validate_text(&"😀".repeat(50_000)).is_ok());
        assert!(validate_text(&"😀".repeat(50_001)).is_err());
        assert!(validate_text(&"\n".repeat(2_000)).is_err());
        assert!(validate_text(&format!("{}\n", "x".repeat(4_999)).repeat(20)).is_ok());
        assert!(validate_text(&format!("{}\n", "x".repeat(5_000)).repeat(20)).is_err());
        assert!(validate_options("edge", "auto", &["zh-CN".into()]).is_ok());
        assert!(validate_options("google", "en", &["ja".into(), "zh-TW".into()]).is_ok());
        assert!(validate_options("other", "auto", &["en".into()]).is_err());
        assert!(validate_options("edge", "none", &["en".into()]).is_err());
        assert!(validate_options("edge", "auto", &[]).is_err());
        assert!(validate_options("edge", "auto", &["auto".into()]).is_err());
        assert!(
            validate_options("edge", "auto", &["en".into(), "en".into(), "en".into()]).is_err()
        );
    }

    #[test]
    fn batches_at_row_and_utf16_limits_without_blank_requests() {
        let lines = vec!["hello"; 65];
        assert_eq!(
            text::plan_batches(&lines, text::ChunkBudget::LEGACY, 0)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            [64, 1]
        );
        let long = "😀".repeat(2_500);
        assert_eq!(
            text::plan_batches(&[&long, "  ", &long, &long], text::ChunkBudget::LEGACY, 0),
            [vec![0, 2], vec![3]]
        );
        assert!(text::plan_batches(&["", "  ", "\t"], text::ChunkBudget::LEGACY, 0).is_empty());
    }

    #[test]
    fn preserves_mixed_newlines_trailing_lines_and_blank_whitespace() {
        let text = "First\r\n \t\nSecond\rThird\n";
        let lines = split_lines(text);
        assert_eq!(lines.texts, ["First", " \t", "Second", "Third", ""]);
        assert_eq!(lines.endings, ["\r\n", "\n", "\r", "\n", ""]);
        let mut translated: Vec<String> = lines.texts.iter().map(|line| line.to_string()).collect();
        for index in text::plan_batches(&lines.texts, text::ChunkBudget::LEGACY, 0)
            .into_iter()
            .flatten()
        {
            translated[index] = "译文".into();
        }
        assert_eq!(
            join_lines(&translated, &lines.endings),
            "译文\r\n \t\n译文\r译文\n"
        );
        let empty = split_lines("");
        assert_eq!(empty.texts, [""]);
    }

    #[tokio::test]
    async fn translation_smoke_parallel_deadline_keeps_peer_result() {
        let peer_started = tokio::sync::Notify::new();
        let deadline = Instant::now() + Duration::from_millis(100);
        let result = translate_targets("en", 2, |index| {
            let peer_started = &peer_started;
            async move {
                with_translation_retries(
                    deadline,
                    Duration::ZERO,
                    TRANSLATION_RETRY_LIMIT,
                    || async {
                        if index == 0 {
                            peer_started.notified().await;
                            Ok(("peer result".into(), Vec::new()))
                        } else {
                            peer_started.notify_one();
                            std::future::pending().await
                        }
                    },
                )
                .await
            }
        })
        .await;
        assert_eq!(result.translations, ["peer result", ""]);
        assert_eq!(result.errors, [None, Some(TRANSLATION_TIMEOUT.into())]);
    }

    #[test]
    fn translation_smoke_keeps_completed_columns_in_order() {
        for failed in [0, 1] {
            let result = collect_columns(
                "auto",
                (0..2)
                    .map(|index| {
                        if index == failed {
                            Err(TRANSLATION_TIMEOUT.into())
                        } else {
                            Ok((
                                "complete".into(),
                                vec![crate::model::LanguageDetection {
                                    language: "fr".into(),
                                    raw_language: "fr".into(),
                                    score: None,
                                }],
                            ))
                        }
                    })
                    .collect(),
            );
            assert_eq!(result.translations[failed], "");
            assert_eq!(result.translations[1 - failed], "complete");
            assert_eq!(result.errors[failed].as_deref(), Some(TRANSLATION_TIMEOUT));
            assert_eq!(result.errors[1 - failed], None);
            assert_eq!(result.source_language, "fr");
        }
    }

    #[tokio::test]
    async fn translation_smoke_retries_only_transient_failures() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        assert_eq!(TRANSLATION_RETRY_LIMIT, 3);
        assert_eq!(TRANSLATION_RETRY_DELAY, Duration::from_millis(300));
        let calls = AtomicUsize::new(0);
        let deadline = Instant::now() + Duration::from_secs(2);
        let result =
            with_translation_retries(deadline, Duration::ZERO, TRANSLATION_RETRY_LIMIT, || {
                let attempt = calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    if attempt < TRANSLATION_RETRY_LIMIT {
                        Err(status_error(503).unwrap())
                    } else {
                        Ok(attempt)
                    }
                })
            })
            .await
            .unwrap();
        assert_eq!(result, TRANSLATION_RETRY_LIMIT);
        assert_eq!(calls.load(Ordering::SeqCst), TRANSLATION_RETRY_LIMIT + 1);

        // Zero retry limit fails fast on the first attempt without retrying.
        calls.store(0, Ordering::SeqCst);
        let fast_err = with_translation_retries(deadline, Duration::ZERO, 0, || {
            calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err::<usize, _>(status_error(503).unwrap()) })
        })
        .await
        .unwrap_err();
        assert!(fast_err.contains("HTTP 503"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        calls.store(0, Ordering::SeqCst);
        let error =
            with_translation_retries(deadline, Duration::ZERO, TRANSLATION_RETRY_LIMIT, || {
                let attempt = calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(
                    async move { Err::<usize, _>(status_error(500 + attempt as u16).unwrap()) },
                )
            })
            .await
            .unwrap_err();
        assert!(error.contains("HTTP 503"));
        assert_eq!(calls.load(Ordering::SeqCst), TRANSLATION_RETRY_LIMIT + 1);

        calls.store(0, Ordering::SeqCst);
        let ready =
            with_translation_retries(deadline, Duration::ZERO, TRANSLATION_RETRY_LIMIT, || {
                calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok("ready") })
            })
            .await
            .unwrap();
        assert_eq!(ready, "ready");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        for code in [301, 400, 401, 403, 429] {
            calls.store(0, Ordering::SeqCst);
            let error =
                with_translation_retries(deadline, Duration::ZERO, TRANSLATION_RETRY_LIMIT, || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    std::future::ready(Err::<(), _>(status_error(code).unwrap()))
                })
                .await
                .unwrap_err();
            assert_eq!(error, status_error(code).unwrap().message);
            assert_eq!(calls.load(Ordering::SeqCst), 1, "HTTP {code}");
        }
    }

    #[tokio::test]
    async fn translation_smoke_budget_cancels_pending_batch_and_blocks_new_work() {
        let deadline = Instant::now() + Duration::from_millis(25);
        let error =
            with_translation_retries(deadline, Duration::ZERO, TRANSLATION_RETRY_LIMIT, || {
                std::future::pending::<Result<(), BatchError>>()
            })
            .await
            .unwrap_err();
        assert_eq!(error, TRANSLATION_TIMEOUT);
        let error =
            with_translation_retries(deadline, Duration::ZERO, TRANSLATION_RETRY_LIMIT, || {
                panic!("expired budget must not send another request");
                #[allow(unreachable_code)]
                std::future::ready(Ok(()))
            })
            .await
            .unwrap_err();
        assert_eq!(error, TRANSLATION_TIMEOUT);
        let deadline = Instant::now() + Duration::from_millis(25);
        let mut attempts = 0;
        let error = with_translation_retries(
            deadline,
            Duration::from_secs(1),
            TRANSLATION_RETRY_LIMIT,
            || {
                attempts += 1;
                std::future::ready(Err::<(), _>(status_error(503).unwrap()))
            },
        )
        .await
        .unwrap_err();
        assert_eq!(error, TRANSLATION_TIMEOUT);
        assert_eq!(attempts, 1);
    }

    #[test]
    fn auto_detection_describes_mixed_sources_instead_of_counting_lines() {
        assert_eq!(
            matched_language(&[
                Some("en".into()),
                Some("zh-CN".into()),
                Some("zh-CN".into())
            ]),
            Some("mul".into())
        );
        assert_eq!(matched_language(&[Some("th".into())]), Some("th".into()));
    }

    #[test]
    fn provider_catalogs_accept_additional_languages_and_reject_other_engines_targets() {
        assert!(validate_options("google", "auto", &["eo".into()]).is_ok());
        assert!(validate_options("edge", "sw", &["en".into()]).is_ok());
        assert!(validate_options("edge", "auto", &["eo".into()]).is_err());
    }

    #[test]
    fn stored_apple_preference_never_silently_falls_back_to_cloud() {
        let preferences = Preferences::from_store(
            |key| (key == "translation_engine").then(|| "apple".into()),
            "meta",
        );
        assert_eq!(preferences.engine, "apple");
        if !apple_available() {
            assert_eq!(
                validate_options("apple", "auto", &["en".into()]).unwrap_err(),
                apple::UNAVAILABLE
            );
        }
        assert!(validate_options("apple", "auto", &["eo".into()]).is_err());
    }

    #[test]
    fn frontend_catalog_matches_each_backend_provider() {
        for (engine, data, backend_list) in [
            (
                "google",
                include_str!("../../../src/shared/languages/google.json"),
                google::languages(),
            ),
            (
                "edge",
                include_str!("../../../src/shared/languages/edge.json"),
                edge::languages(),
            ),
            (
                "apple",
                include_str!("../../../src/shared/languages/apple.json"),
                apple::baseline_languages(),
            ),
        ] {
            let frontend: serde_json::Value = serde_json::from_str(data).unwrap();
            let backend = serde_json::to_value(backend_list).unwrap();
            assert_eq!(backend, frontend, "{engine} catalogs diverged");
        }
    }

    #[test]
    fn oversize_prepared_units_never_make_an_empty_batch() {
        let expanded = "&amp;".repeat(5000);
        assert_eq!(
            text::plan_batches(&[&expanded, "later"], text::ChunkBudget::LEGACY, 0),
            vec![vec![0], vec![1]]
        );
    }

    #[test]
    fn dense_sentences_keep_the_original_line_request_budget() {
        let line = "Hi. ".repeat(1000);
        let input = std::iter::repeat_n(line.as_str(), 20)
            .collect::<Vec<_>>()
            .join("\n");
        validate_text(&input).unwrap();
        let prepared = text::units(&input, true);
        assert_eq!(prepared.iter().filter(|unit| unit.translate).count(), 20);
        assert_eq!(
            prepared
                .iter()
                .map(|unit| unit.original)
                .collect::<String>(),
            input
        );
    }

    #[tokio::test]
    async fn empty_and_literal_inputs_do_not_initialize_the_network_client() {
        for engine in ["google", "edge"] {
            for input in [
                "",
                " \t\r\n",
                "12345",
                "`npm run build`",
                "https://example.com",
                "```rust\nlet x = 1;\n```\n",
            ] {
                let result = translate(
                    engine,
                    input,
                    "auto",
                    &["en".into()],
                    "not-a-valid-proxy",
                    true,
                )
                .await
                .unwrap();
                assert_eq!(result.translations, [input]);
                assert_eq!(result.source_language, "und");
                assert!(result.detections.is_empty());
            }
        }
    }

    #[test]
    fn merges_only_matching_nonzero_detections_for_sentence_context() {
        let input = "  She bought a bicycle. She rides it to school.  \r\n中文。English.";
        let units = text::units(input, true);
        let detections = units
            .iter()
            .map(|unit| {
                unit.translate.then(|| crate::model::LanguageDetection {
                    raw_language: if unit.original.contains("中文") {
                        "zh-Hans"
                    } else {
                        "en"
                    }
                    .into(),
                    language: if unit.original.contains("中文") {
                        "zh-CN"
                    } else {
                        "en"
                    }
                    .into(),
                    score: Some(1.0),
                })
            })
            .collect::<Vec<_>>();
        let context = context_groups(
            input,
            &units,
            &detections,
            text::ProtectionMode::Html,
            text::ChunkBudget::LEGACY,
        );
        assert_eq!(context.len(), 1);
        assert_eq!(
            context[0].0.original,
            "She bought a bicycle. She rides it to school."
        );
        let mut unknown = detections;
        for detection in unknown.iter_mut().flatten() {
            detection.score = Some(0.0);
        }
        assert!(context_groups(
            input,
            &units,
            &unknown,
            text::ProtectionMode::Html,
            text::ChunkBudget::LEGACY,
        )
        .is_empty());
    }

    #[tokio::test]
    async fn optional_context_keeps_validated_first_round_on_failure() {
        let input = "First sentence. Second sentence.\nRun `npm run build`. Then continue.";
        for failure in ["provider", "protected text", "deadline", "none"] {
            let calls = std::cell::Cell::new(0);
            let budget = Duration::from_millis(100);
            let deadline = Instant::now() + budget;
            let (output, detections) = run_target_pipeline(
                input,
                "auto",
                text::ProtectionMode::PlainText,
                text::ChunkBudget::LEGACY,
                0,
                deadline,
                TRANSLATION_RETRY_LIMIT,
                &(),
                |_, active| {
                    let round = calls.get();
                    calls.set(round + 1);
                    let owned: Vec<String> = active.iter().map(|s| (*s).to_string()).collect();
                    Box::pin(async move {
                        if round > 0 {
                            assert_eq!(owned.len(), 2);
                            if failure == "provider" {
                                return Err(BatchError::permanent("context failed"));
                            }
                            if failure == "deadline" {
                                return std::future::pending().await;
                            }
                        }
                        Ok(owned
                            .iter()
                            .enumerate()
                            .map(|(index, text)| SegmentResult {
                                text: if round > 0 && index == 1 && failure == "protected text" {
                                    "Missing the protected command".into()
                                } else {
                                    text.replace(
                                        "First",
                                        if round == 0 { "Initial" } else { "Joined" },
                                    )
                                },
                                detection: Some(crate::model::LanguageDetection {
                                    raw_language: "en".into(),
                                    language: "en".into(),
                                    score: Some(if round == 0 { 1.0 } else { 0.5 }),
                                }),
                            })
                            .collect())
                    })
                },
            )
            .await
            .unwrap_or_else(|error| panic!("{failure}: {error}"));
            assert_eq!(calls.get(), 2, "{failure}");
            let (replacement, count, score) = if failure == "none" {
                ("Joined", 2, 0.5)
            } else {
                ("Initial", 4, 1.0)
            };
            assert_eq!(output, input.replace("First", replacement), "{failure}");
            assert_eq!(detections.len(), count, "{failure}");
            assert!(detections.iter().all(|value| value.score == Some(score)));
            if failure == "deadline" {
                assert!(Instant::now() >= deadline);
            }
        }
    }

    #[test]
    fn context_replacement_preserves_surrounding_whitespace_and_code_fences() {
        let input = "  First sentence. Second sentence.  \r\n```\nuntouched();\n```\n\tRun `npm run build`. Visit https://example.com.\n";
        let units = text::units(input, true);
        let detections = units
            .iter()
            .map(|unit| {
                unit.translate.then(|| crate::model::LanguageDetection {
                    raw_language: "en".into(),
                    language: "en".into(),
                    score: None,
                })
            })
            .collect::<Vec<_>>();
        let groups = context_groups(
            input,
            &units,
            &detections,
            text::ProtectionMode::Html,
            text::ChunkBudget::LEGACY,
        );
        assert_eq!(groups.len(), 2);
        let mut outputs = units
            .iter()
            .map(|unit| unit.original.to_owned())
            .collect::<Vec<_>>();
        for (unit, range) in groups {
            for index in range.clone() {
                outputs[index].clear();
            }
            outputs[range.start] = unit.restore(&unit.prepared).unwrap();
        }
        assert_eq!(outputs.concat(), input);
    }

    #[test]
    fn translation_client_caches_by_proxy_key_with_bounded_capacity() {
        let _c1 = translation_client("", false).unwrap();
        let _c2 = translation_client("http://127.0.0.1:8080", false).unwrap();
        let _c3 = translation_client("http://127.0.0.1:8080", true).unwrap();
        let _c4 = translation_client("http://127.0.0.1:8080", true).unwrap();
        let cache = crate::lock_or_recover(translation_client_cache());
        assert!(cache.iter().any(|(key, _)| *key == (false, String::new())));
        assert!(cache
            .iter()
            .any(|(key, _)| *key == (true, "http://127.0.0.1:8080".to_string())));
        assert!(cache.len() <= MAX_CACHED_CLIENTS);
    }

    #[tokio::test]
    async fn gateway_fallback_follows_three_engine_chains_and_respects_toggle() {
        assert_eq!(
            EngineId::Edge.fallback_chain(),
            [EngineId::Edge, EngineId::Google, EngineId::Apple]
        );
        assert_eq!(
            EngineId::Google.fallback_chain(),
            [EngineId::Google, EngineId::Edge, EngineId::Apple]
        );
        assert_eq!(
            EngineId::Apple.fallback_chain(),
            [EngineId::Apple, EngineId::Edge, EngineId::Google]
        );

        // Edge -> Google fallback on Edge failure (skips Edge-only target `lzh`, reports ALL_ENGINES_FAILED for unresolved slot)
        let mut edge_calls = Vec::new();
        let batch = translate_with_fallback(
            "edge",
            "auto",
            &["zh-CN".into(), "lzh".into()],
            true,
            |engine, targets| {
                edge_calls.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                let targets = targets.to_vec();
                async move {
                    if engine == "edge" {
                        Err("edge_down".into())
                    } else {
                        Ok(TranslationResult {
                            translations: targets.iter().map(|t| format!("google:{t}")).collect(),
                            errors: vec![None; targets.len()],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(
            edge_calls,
            vec![
                ("edge".into(), vec!["zh-CN".into(), "lzh".into()]),
                ("google".into(), vec!["zh-CN".into()]),
            ]
        );
        assert_eq!(batch.translations, vec!["google:zh-CN", ""]);
        assert_eq!(batch.errors, vec![None, Some(ALL_ENGINES_FAILED.into())]);
        assert_eq!(batch.engines, vec!["google", "edge"]);

        // Google -> Edge fallback on Google failure
        let mut google_calls = Vec::new();
        let batch = translate_with_fallback(
            "google",
            "auto",
            &["en".into(), "ab".into()],
            true,
            |engine, targets| {
                google_calls.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                let targets = targets.to_vec();
                async move {
                    if engine == "google" {
                        Err("google_down".into())
                    } else {
                        Ok(TranslationResult {
                            translations: targets.iter().map(|t| format!("edge:{t}")).collect(),
                            errors: vec![None; targets.len()],
                            source_language: "fr".into(),
                            detections: Vec::new(),
                        })
                    }
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(
            google_calls,
            vec![
                ("google".into(), vec!["en".into(), "ab".into()]),
                ("edge".into(), vec!["en".into()]),
            ]
        );
        assert_eq!(batch.translations, vec!["edge:en", ""]);
        assert_eq!(batch.errors, vec![None, Some(ALL_ENGINES_FAILED.into())]);
        assert_eq!(batch.engines, vec!["edge", "google"]);

        // Apple -> Edge -> Google when auto_fallback is ON
        let mut apple_fallback_calls = Vec::new();
        let batch =
            translate_with_fallback("apple", "en", &["zh-CN".into()], true, |engine, targets| {
                apple_fallback_calls.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                let targets = targets.to_vec();
                async move {
                    if engine == "google" {
                        Ok(TranslationResult {
                            translations: targets.iter().map(|t| format!("google:{t}")).collect(),
                            errors: vec![None; targets.len()],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    } else {
                        Err(format!("{engine}_failed"))
                    }
                }
            })
            .await
            .unwrap();
        let mut expected_apple_chain = Vec::new();
        if apple_available() {
            expected_apple_chain.push(("apple".into(), vec!["zh-CN".into()]));
        }
        expected_apple_chain.push(("edge".into(), vec!["zh-CN".into()]));
        expected_apple_chain.push(("google".into(), vec!["zh-CN".into()]));
        assert_eq!(apple_fallback_calls, expected_apple_chain);
        assert_eq!(batch.translations, vec!["google:zh-CN"]);
        assert_eq!(batch.errors, vec![None]);
        assert_eq!(batch.engines, vec!["google"]);

        // Edge -> Google -> Apple (when Apple available); all failing yields ALL_ENGINES_FAILED
        let mut all_fail_calls = Vec::new();
        let batch =
            translate_with_fallback("edge", "en", &["zh-CN".into()], true, |engine, targets| {
                all_fail_calls.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                async move { Err(format!("{engine}_failed")) }
            })
            .await
            .unwrap();
        let mut expected_all_fail = vec![
            ("edge".into(), vec!["zh-CN".into()]),
            ("google".into(), vec!["zh-CN".into()]),
        ];
        if apple_available() {
            expected_all_fail.push(("apple".into(), vec!["zh-CN".into()]));
        }
        assert_eq!(all_fail_calls, expected_all_fail);
        assert_eq!(batch.errors, vec![Some(ALL_ENGINES_FAILED.into())]);

        // When auto_fallback is OFF, only the selected engine runs and preserves its specific error.
        let mut disabled_calls = Vec::new();
        let batch = translate_with_fallback(
            "apple",
            "en",
            &["zh-CN".into()],
            false,
            |engine, targets| {
                disabled_calls.push((engine.to_string(), targets.to_vec()));
                async move { Err("Apple Translate language pack is not downloaded.".into()) }
            },
        )
        .await
        .unwrap();
        assert_eq!(disabled_calls, vec![("apple".into(), vec!["zh-CN".into()])]);
        assert_eq!(batch.engines, vec!["apple"]);
        assert_eq!(
            batch.errors,
            vec![Some(
                "Apple Translate language pack is not downloaded.".into()
            )]
        );
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[tokio::test]
    async fn native_apple_uses_shared_protection_and_ignores_the_cloud_proxy() {
        if !apple_available() {
            return;
        }
        let input = "Keep `git status` and https://example.test unchanged.\r\n  ";
        let result = translate("apple", input, "en", &["en".into()], "invalid proxy", true)
            .await
            .unwrap();
        assert_eq!(result.errors, vec![None]);
        assert_eq!(result.translations, vec![input]);
    }

    #[tokio::test]
    async fn proxy_probe_rejects_malformed_and_credentialed_urls_immediately() {
        for bad in [
            "",
            "http://not-valid:abc",
            "ftp://127.0.0.1:21",
            "http://user:pass@127.0.0.1:7890",
        ] {
            for scope in [
                ProxyProbeScope::Microsoft,
                ProxyProbeScope::Google,
                ProxyProbeScope::LinkPreview,
            ] {
                let result = probe_proxy(scope, bad).await;
                assert_eq!(
                    result,
                    ProxyProbeResult {
                        ok: false,
                        latency_ms: None,
                    }
                );
            }
        }
    }

    #[tokio::test]
    #[ignore = "explicit synthetic network smoke"]
    async fn live_services_translate_synthetic_text() {
        let input = "Nami synthetic test.\n\nHello & <world>\r\n";
        let targets = vec!["zh-CN".to_string(), "ja".to_string()];
        for engine in ["edge", "google"] {
            let result = translate(engine, input, "auto", &targets, "", false)
                .await
                .unwrap_or_else(|error| panic!("{engine} synthetic smoke failed: {error}"));
            assert_eq!(result.translations.len(), targets.len());
            assert!(!result.detections.is_empty());
            for output in result.translations {
                let lines = split_lines(&output);
                assert_eq!(lines.texts.len(), 4);
                assert_eq!(lines.endings, ["\n", "\n", "\r\n", ""]);
                assert!(lines.texts[1].is_empty() && lines.texts[3].is_empty());
                assert!(!lines.texts[0].trim().is_empty());
                let special = lines.texts[2];
                assert!(!special.trim().is_empty());
                assert!(special.contains('<') && special.contains('>'));
                assert!(!special.contains("&amp;") && !special.contains("&lt;"));
            }
            println!("{engine} PASS");
        }
    }

    #[tokio::test]
    #[ignore = "explicit synthetic network smoke"]
    async fn live_services_mixed_text_and_protected_code() {
        let input = "今天的会议取消了。Please send the report tomorrow.\r\n请执行 `npm run build` 并访问 https://example.com/test?a=1&b=2 。\nPlease run `cargo test` and visit https://example.com/docs today.";
        for engine in ["google", "edge"] {
            let result = translate(
                engine,
                input,
                "auto",
                &["en".into(), "zh-CN".into()],
                "",
                false,
            )
            .await
            .unwrap_or_else(|error| panic!("{engine}: {error}"));
            assert_eq!(result.source_language, "mul");
            assert!(result.detections.iter().any(|d| d.language == "en"));
            assert!(result.detections.iter().any(|d| d.language == "zh-CN"));
            for translated in &result.translations {
                assert!(
                    translated.contains("`npm run build`"),
                    "{engine}: command changed"
                );
                assert!(
                    translated.contains("`cargo test`"),
                    "{engine}: English code changed"
                );
                assert!(
                    translated.contains("https://example.com/test?a=1&b=2"),
                    "{engine}: URL changed"
                );
                assert!(
                    translated.contains("https://example.com/docs"),
                    "{engine}: English URL changed"
                );
                assert_eq!(translated.matches("\r\n").count(), 1);
                assert!(!translated.contains("<span") && !translated.contains("nami-code-"));
            }
            assert!(
                !result.translations[0].contains("今天的会议取消了"),
                "{engine}: Chinese sentence left in English result"
            );
            assert!(
                !result.translations[1].contains("Please send the report tomorrow"),
                "{engine}: English sentence left in Chinese result"
            );
        }
    }

    #[tokio::test]
    #[ignore = "explicit synthetic network smoke"]
    async fn live_services_technical_sentence_protects_bare_commands() {
        let input = "请检查 useEffect 的 dependency array，然后执行 npm run build。";
        for engine in ["google", "edge"] {
            let result = translate(engine, input, "auto", &["en".into()], "", false)
                .await
                .unwrap();
            assert!(
                result.translations[0].contains("npm run build"),
                "{engine}: command changed"
            );
            assert!(
                !result.translations[0].contains("请检查")
                    && !result.translations[0].contains("然后执行"),
                "{engine}: untranslated prose"
            );
        }
    }

    #[tokio::test]
    #[ignore = "explicit synthetic network smoke"]
    async fn live_google_preserves_monolingual_sentence_context() {
        let result = translate(
            "google",
            "田中さんは新しい自転車を買いました。それで毎日学校に通っています。",
            "auto",
            &["en".into()],
            "",
            false,
        )
        .await
        .unwrap();
        assert!(result.translations[0].contains("Tanaka"));
        assert!(
            !result.translations[0].contains("I go"),
            "sentence splitting lost the subject"
        );
        assert_eq!(result.source_language, "ja");
    }

    #[tokio::test]
    #[ignore = "explicit synthetic network smoke"]
    async fn live_services_handle_long_single_line_over_5000_chars() {
        let long_line =
            "The observatory team reviewed archived measurements carefully. ".repeat(100);
        assert!(long_line.encode_utf16().count() > 6_000);
        for engine in ["edge", "google"] {
            let result = translate(engine, &long_line, "en", &["zh-CN".into()], "", false)
                .await
                .unwrap_or_else(|e| panic!("{engine}: {e}"));
            assert_eq!(result.errors, vec![None]);
            assert!(result.translations[0].chars().count() > 1_000);
            println!(
                "{engine} long single line PASS ({} chars)",
                result.translations[0].chars().count()
            );
        }
    }

    #[test]
    fn slice_byte_range_computes_relative_offsets_across_utf8_and_boundaries() {
        let input = "  First 日本語. Second sentence.  \n";
        let first = &input[2..17];
        assert_eq!(slice_byte_range(input, first), 2..17);
        assert_eq!(&input[slice_byte_range(input, first)], first);

        let tail = &input[input.len()..];
        assert_eq!(slice_byte_range(input, tail), input.len()..input.len());

        let units = text::units(input, true);
        for unit in &units {
            let range = slice_byte_range(input, unit.original);
            assert_eq!(&input[range], unit.original);
        }
    }

    #[tokio::test]
    async fn table_pipeline_skips_auto_context_refinement_and_reassembles_delimited_output() {
        let rows = vec![
            vec!["Plan".into(), "Price".into(), "Summary".into()],
            vec![
                "Starter".into(),
                "$9".into(),
                "First sentence. Second sentence?".into(),
            ],
        ];
        let input = "Plan,Price,Summary\nStarter,$9,\"First sentence. Second sentence?\"";
        let units = text::table_units_with_mode(&rows, text::ProtectionMode::PlainText);
        let calls = std::cell::Cell::new(0usize);
        let deadline = Instant::now() + Duration::from_secs(2);
        let layout = text::TableLayout {
            format: text::TableFormat::Csv,
            row_count: 2,
            col_count: 3,
        };

        let (output, detections) = run_target_pipeline_with_units(
            input,
            &units,
            "auto",
            text::ProtectionMode::PlainText,
            text::ChunkBudget::LEGACY,
            0,
            deadline,
            TRANSLATION_RETRY_LIMIT,
            Some(layout),
            &(),
            |_, active| {
                calls.set(calls.get() + 1);
                // Must translate whole cells instead of splitting sentences, and skip $9.
                assert_eq!(
                    active,
                    &[
                        "Plan",
                        "Price",
                        "Summary",
                        "Starter",
                        "First sentence. Second sentence?"
                    ]
                );
                let out = vec![
                    "方案".into(),
                    "价格".into(),
                    "摘要".into(),
                    "入门版".into(),
                    "第一句, 第二句？".into(),
                ];
                Box::pin(async move {
                    Ok(out
                        .into_iter()
                        .map(|text| SegmentResult {
                            text,
                            detection: Some(crate::model::LanguageDetection {
                                raw_language: "en".into(),
                                language: "en".into(),
                                score: Some(0.95),
                            }),
                        })
                        .collect())
                })
            },
        )
        .await
        .unwrap();

        assert_eq!(
            calls.get(),
            1,
            "table mode must not issue auto context refinement requests"
        );
        assert_eq!(detections.len(), 5);
        assert_eq!(output, "方案,价格,摘要\n入门版,$9,\"第一句, 第二句？\"");
    }
}
