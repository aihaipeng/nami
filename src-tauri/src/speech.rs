use serde::{Deserialize, Serialize};

pub const DEFAULT_SPEECH_RATE: &str = "1.0";
pub const SPEECH_RATES: &[&str] = &["0.75", "0.9", "1.0", "1.15", "1.3", "1.5"];
pub const MAX_SPEECH_UTF16_LEN: usize = 100_000;
pub const LANGUAGE_SAMPLE_MAX_CHARS: usize = 512;
const CHUNK_TARGET_CHARS: usize = 400;
const CHUNK_HARD_LIMIT_CHARS: usize = 550;
const HIGH_CONFIDENCE_THRESHOLD: f64 = 0.25;
const FALLBACK_CONFIDENCE_THRESHOLD: f64 = 0.15;

#[derive(Clone, Debug, PartialEq)]
pub struct LanguageHypothesis {
    pub language: String,
    pub confidence: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechTarget {
    pub scope: crate::model::TranslationScope,
    pub record_id: Option<String>,
    pub tab: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechState {
    pub speaking: bool,
    pub scope: Option<crate::model::TranslationScope>,
    pub record_id: Option<String>,
    pub tab: Option<String>,
}

impl SpeechState {
    pub fn idle() -> Self {
        Self::default()
    }

    pub fn active(target: &SpeechTarget) -> Self {
        Self {
            speaking: true,
            scope: Some(target.scope),
            record_id: target.record_id.clone(),
            tab: target.tab.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceCandidate {
    pub identifier: String,
    pub language: String,
    pub name: String,
    pub quality: i64,
    pub is_novelty: bool,
    pub is_personal: bool,
}

pub fn is_valid_speech_rate(rate: &str) -> bool {
    SPEECH_RATES.contains(&rate.trim())
}

pub fn normalize_speech_rate(rate: Option<&str>) -> String {
    rate.map(str::trim)
        .filter(|value| is_valid_speech_rate(value))
        .unwrap_or(DEFAULT_SPEECH_RATE)
        .to_string()
}

/// Maps user-facing speed presets onto AVSpeechUtterance's non-linear rate scale,
/// where `default` (~0.5) represents 1.0x normal speaking speed.
pub fn av_speech_rate(rate_key: &str, min: f32, default: f32, max: f32) -> f32 {
    let multiplier = match rate_key.trim() {
        "0.75" => 0.80_f32,
        "0.9" => 0.92_f32,
        "1.15" => 1.08_f32,
        "1.3" => 1.18_f32,
        "1.5" => 1.28_f32,
        _ => 1.0_f32,
    };
    let lower = min.min(max);
    let upper = min.max(max);
    (default * multiplier).clamp(lower, upper)
}

pub fn is_speakable_language_code(code: &str) -> bool {
    let trimmed = code.trim();
    !trimmed.is_empty()
        && !matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "auto" | "mul" | "und" | "none"
        )
}

fn normalize_tag(tag: &str) -> String {
    tag.trim().replace('_', "-").to_ascii_lowercase()
}

fn primary_subtag(tag: &str) -> &str {
    tag.split('-').next().unwrap_or(tag)
}

fn canonical_language_alias(tag: &str) -> String {
    let normalized = normalize_tag(tag);
    match normalized.as_str() {
        "iw" => "he".into(),
        "in" => "id".into(),
        "jw" => "jv".into(),
        "tl" => "fil".into(),
        "no" => "nb".into(),
        "zh-hans" | "zh-cn" | "zh-sg" | "zh-chs" => "zh-cn".into(),
        "zh-hant" | "zh-tw" | "zh-cht" => "zh-tw".into(),
        "zh-hk" | "zh-mo" => "zh-hk".into(),
        "yue" | "yue-hk" | "yue-hant" | "yue-hant-hk" => "zh-hk".into(),
        _ if normalized.starts_with("iw-") => format!("he-{}", &normalized[3..]),
        _ if normalized.starts_with("in-") => format!("id-{}", &normalized[3..]),
        _ if normalized.starts_with("jw-") => format!("jv-{}", &normalized[3..]),
        _ if normalized.starts_with("tl-") => format!("fil-{}", &normalized[3..]),
        _ if normalized.starts_with("no-") => format!("nb-{}", &normalized[3..]),
        _ if normalized.starts_with("zh-hans-") => "zh-cn".into(),
        _ if normalized.starts_with("zh-hant-hk") || normalized.starts_with("zh-hant-mo") => {
            "zh-hk".into()
        }
        _ if normalized.starts_with("zh-hant-") => "zh-tw".into(),
        _ => normalized,
    }
}

fn is_known_novelty_identifier(identifier: &str) -> bool {
    let lower = identifier.to_ascii_lowercase();
    if !lower.starts_with("com.apple.speech.synthesis.voice.") {
        return false;
    }
    let suffix = &lower["com.apple.speech.synthesis.voice.".len()..];
    matches!(
        suffix,
        "albert"
            | "badnews"
            | "bahh"
            | "bells"
            | "boing"
            | "bubbles"
            | "cellos"
            | "deranged"
            | "goodnews"
            | "hysterical"
            | "jester"
            | "junior"
            | "kathy"
            | "organ"
            | "princess"
            | "ralph"
            | "superstar"
            | "trinoids"
            | "whisper"
            | "wobble"
            | "zarvox"
    )
}

fn quality_rank(voice: &VoiceCandidate) -> u8 {
    let lower = voice.identifier.to_ascii_lowercase();
    let id_rank = if lower.contains(".premium.") || lower.ends_with(".premium") {
        3
    } else if lower.contains(".enhanced.") || lower.ends_with(".enhanced") {
        2
    } else {
        1
    };
    let api_rank = match voice.quality {
        3.. => 3,
        2 => 2,
        _ => 1,
    };
    api_rank.max(id_rank)
}

fn natural_engine_rank(voice: &VoiceCandidate) -> u8 {
    let lower = voice.identifier.to_ascii_lowercase();
    if lower.contains("eloquence") {
        0
    } else if lower.starts_with("com.apple.voice.") || lower.starts_with("com.apple.ttsbundle.") {
        2
    } else {
        1
    }
}

fn preferred_region_rank(requested: &str, voice_tag: &str) -> u8 {
    let preferred: &[&str] = match requested {
        "en" => &["en-us", "en-gb", "en-au", "en-ca"],
        "zh-cn" => &["zh-cn", "zh-hans", "zh-hans-cn"],
        "zh-tw" => &["zh-tw", "zh-hant", "zh-hant-tw"],
        "zh-hk" => &["zh-hk", "yue-hk", "yue"],
        "pt" => &["pt-br", "pt-pt"],
        "pt-pt" => &["pt-pt", "pt-br"],
        "es" => &["es-es", "es-mx", "es-419"],
        "fr" => &["fr-fr", "fr-ca"],
        "de" => &["de-de", "de-at", "de-ch"],
        "ar" => &["ar-001", "ar-sa"],
        "nl" => &["nl-nl", "nl-be"],
        "it" => &["it-it"],
        "ja" => &["ja-jp"],
        "ko" => &["ko-kr"],
        "ru" => &["ru-ru"],
        "he" => &["he-il"],
        "nb" => &["nb-no"],
        "fil" => &["fil-ph", "tl-ph"],
        _ => &[],
    };
    if let Some(position) = preferred
        .iter()
        .position(|candidate| *candidate == voice_tag)
    {
        (preferred.len() - position) as u8
    } else {
        0
    }
}

fn match_locale_bucket(requested: &str, voice_raw_tag: &str) -> Option<u8> {
    let voice_tag = canonical_language_alias(voice_raw_tag);
    if voice_tag.is_empty() {
        return None;
    }

    // Keep Simplified Chinese, Traditional Chinese, and Cantonese distinct.
    if matches!(requested, "zh-cn" | "zh-tw" | "zh-hk") {
        return (voice_tag == requested).then_some(2);
    }
    if requested == "zh" {
        return match voice_tag.as_str() {
            "zh-cn" => Some(2),
            "zh-tw" => Some(1),
            _ => None,
        };
    }

    if requested == voice_tag {
        return Some(2);
    }

    let req_has_subtag = requested.contains('-');
    let req_primary = primary_subtag(requested);
    let voice_primary = primary_subtag(&voice_tag);

    if req_primary != voice_primary {
        return None;
    }

    // Specific script/region requests (e.g. pt-PT, sr-Latn) strictly prefer exact match,
    // falling back to another region of the same base language only when non-script-divergent.
    if req_has_subtag {
        if matches!(
            requested,
            "sr-latn" | "sr-cyrl" | "mn-mong" | "mn-cyrl" | "uz-cyrl" | "az-cyrl"
        ) {
            return None;
        }
        Some(1)
    } else {
        // Generic base language code (e.g. "en", "fr", "es"): treat all regional voices
        // in the same bucket so Premium/Enhanced voices win over default compact voices.
        Some(2)
    }
}

pub fn select_best_voice<'a>(
    language_code: &str,
    voices: &'a [VoiceCandidate],
) -> Option<&'a VoiceCandidate> {
    if !is_speakable_language_code(language_code) {
        return None;
    }
    let requested = canonical_language_alias(language_code);
    voices
        .iter()
        .filter(|voice| {
            !voice.is_novelty
                && !voice.is_personal
                && !is_known_novelty_identifier(&voice.identifier)
        })
        .filter_map(|voice| {
            let bucket = match_locale_bucket(&requested, &voice.language)?;
            let normalized_voice = canonical_language_alias(&voice.language);
            let score = (
                bucket,
                quality_rank(voice),
                natural_engine_rank(voice),
                preferred_region_rank(&requested, &normalized_voice),
            );
            Some((score, voice))
        })
        .max_by(|(score_a, voice_a), (score_b, voice_b)| {
            score_a
                .cmp(score_b)
                .then_with(|| voice_b.identifier.cmp(&voice_a.identifier))
        })
        .map(|(_, voice)| voice)
}

fn is_sentence_terminator(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？' | '!' | '?' | ';' | '；' | '…' | '.')
}

fn is_closing_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '"' | '\'' | ')' | ']' | '}' | '”' | '’' | '）' | '】' | '》' | '」' | '』'
    )
}

fn split_long_sentence(sentence: &str) -> Vec<String> {
    let trimmed = sentence.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.chars().count() <= CHUNK_HARD_LIMIT_CHARS {
        return vec![trimmed.to_string()];
    }

    let mut chunks = Vec::new();
    let mut start = 0usize;
    let bytes = trimmed.as_bytes();
    while start < bytes.len() {
        let rest = &trimmed[start..];
        let rest_trimmed = rest.trim_start();
        let leading = rest.len() - rest_trimmed.len();
        start += leading;
        if start >= bytes.len() {
            break;
        }
        let slice = &trimmed[start..];
        if slice.chars().count() <= CHUNK_HARD_LIMIT_CHARS {
            let part = slice.trim();
            if !part.is_empty() {
                chunks.push(part.to_string());
            }
            break;
        }

        let mut char_count = 0usize;
        let mut soft_break = None;
        let mut hard_end = slice.len();
        for (idx, ch) in slice.char_indices() {
            char_count += 1;
            let next_byte = idx + ch.len_utf8();
            if char_count <= CHUNK_TARGET_CHARS {
                if matches!(ch, ',' | '，' | '、' | ':' | '：') || ch.is_whitespace() {
                    soft_break = Some(next_byte);
                }
            } else if soft_break.is_none()
                && (matches!(ch, ',' | '，' | '、' | ':' | '：') || ch.is_whitespace())
            {
                soft_break = Some(next_byte);
            }
            if char_count >= CHUNK_HARD_LIMIT_CHARS {
                hard_end = next_byte;
                break;
            }
        }
        let cut = soft_break.filter(|&pos| pos > 0).unwrap_or(hard_end);
        let part = slice[..cut].trim();
        if !part.is_empty() {
            chunks.push(part.to_string());
        }
        start += cut;
    }
    chunks
}

fn split_paragraph(paragraph: &str) -> Vec<String> {
    let trimmed = paragraph.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.chars().count() <= CHUNK_TARGET_CHARS {
        return vec![trimmed.to_string()];
    }

    let mut sentences = Vec::new();
    let mut start = 0usize;
    let mut chars = trimmed.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if !is_sentence_terminator(ch) {
            continue;
        }
        let mut end = idx + ch.len_utf8();
        if ch == '.' {
            // Avoid splitting decimals or URLs like "3.14" or "example.com".
            let next_char = chars.peek().map(|&(_, next)| next);
            if next_char.is_some_and(|next| next.is_alphanumeric()) {
                continue;
            }
        }
        while let Some(&(next_idx, next_ch)) = chars.peek() {
            if is_sentence_terminator(next_ch) || is_closing_punctuation(next_ch) {
                end = next_idx + next_ch.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let part = trimmed[start..end].trim();
        if !part.is_empty() {
            sentences.push(part);
        }
        start = end;
    }
    if start < trimmed.len() {
        let tail = trimmed[start..].trim();
        if !tail.is_empty() {
            sentences.push(tail);
        }
    }

    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;
    for sentence in sentences {
        for piece in split_long_sentence(sentence) {
            let piece_chars = piece.chars().count();
            if current.is_empty() {
                current = piece;
                current_chars = piece_chars;
            } else if current_chars + 1 + piece_chars <= CHUNK_TARGET_CHARS {
                current.push(' ');
                current.push_str(&piece);
                current_chars += 1 + piece_chars;
            } else {
                chunks.push(std::mem::take(&mut current));
                current = piece;
                current_chars = piece_chars;
            }
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

pub fn split_speech_chunks(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        chunks.extend(split_paragraph(trimmed));
    }
    chunks
}

pub fn speech_language_sample(text: &str) -> String {
    let mut sample = String::new();
    let mut count = 0usize;
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if count > 0 {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if count + 1 >= LANGUAGE_SAMPLE_MAX_CHARS {
                break;
            }
            sample.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= LANGUAGE_SAMPLE_MAX_CHARS {
            break;
        }
        sample.push(ch);
        count += 1;
    }
    sample
}

#[derive(Default)]
struct ScriptCounts {
    han: usize,
    kana: usize,
    hangul: usize,
    latin: usize,
    latin_non_ascii: usize,
    cyrillic: usize,
    arabic: usize,
    hebrew: usize,
    thai: usize,
    greek: usize,
    devanagari: usize,
    total_letters: usize,
}

fn is_han(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2EBEF
            | 0x30000..=0x323AF
    )
}

fn is_kana(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x309F | 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F
    )
}

fn is_hangul(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF | 0xD7B0..=0xD7FF
    )
}

fn is_latin(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x024F | 0x1E00..=0x1EFF
    )
}

fn count_scripts(sample: &str) -> ScriptCounts {
    let mut counts = ScriptCounts::default();
    for ch in sample.chars() {
        if !ch.is_alphabetic() {
            continue;
        }
        counts.total_letters += 1;
        if is_han(ch) {
            counts.han += 1;
        } else if is_kana(ch) {
            counts.kana += 1;
        } else if is_hangul(ch) {
            counts.hangul += 1;
        } else if is_latin(ch) {
            counts.latin += 1;
            if !ch.is_ascii() {
                counts.latin_non_ascii += 1;
            }
        } else if matches!(ch as u32, 0x0400..=0x052F) {
            counts.cyrillic += 1;
        } else if matches!(ch as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF) {
            counts.arabic += 1;
        } else if matches!(ch as u32, 0x0590..=0x05FF) {
            counts.hebrew += 1;
        } else if matches!(ch as u32, 0x0E00..=0x0E7F) {
            counts.thai += 1;
        } else if matches!(ch as u32, 0x0370..=0x03FF) {
            counts.greek += 1;
        } else if matches!(ch as u32, 0x0900..=0x097F) {
            counts.devanagari += 1;
        }
    }
    counts
}

fn format_resolved_language(code: &str) -> String {
    let alias = canonical_language_alias(code);
    match alias.as_str() {
        "zh-cn" => "zh-CN".into(),
        "zh-tw" => "zh-TW".into(),
        "zh-hk" => "zh-HK".into(),
        _ => {
            let mut parts = alias.split('-');
            let Some(first) = parts.next() else {
                return String::new();
            };
            let mut out = first.to_string();
            for part in parts {
                out.push('-');
                if part.len() == 2 {
                    out.push_str(&part.to_ascii_uppercase());
                } else if part.len() == 4 {
                    let mut chars = part.chars();
                    if let Some(head) = chars.next() {
                        out.push(head.to_ascii_uppercase());
                        out.push_str(chars.as_str());
                    }
                } else {
                    out.push_str(part);
                }
            }
            out
        }
    }
}

fn is_cjk_language(code: &str) -> bool {
    let alias = canonical_language_alias(code);
    matches!(primary_subtag(&alias), "zh" | "ja" | "ko" | "yue")
}

fn is_chinese_language(code: &str) -> bool {
    let alias = canonical_language_alias(code);
    matches!(primary_subtag(&alias), "zh" | "yue")
}

fn push_candidate(candidates: &mut Vec<String>, code: String) {
    if !code.is_empty() && !candidates.iter().any(|existing| existing == &code) {
        candidates.push(code);
    }
}

fn push_chinese_with_fallbacks(candidates: &mut Vec<String>, preferred: &str) {
    let formatted = format_resolved_language(preferred);
    let primary = match formatted.as_str() {
        "zh-TW" => "zh-TW",
        "zh-HK" => "zh-HK",
        _ => "zh-CN",
    };
    push_candidate(candidates, primary.into());
    for fallback in ["zh-CN", "zh-TW", "zh-HK"] {
        push_candidate(candidates, fallback.into());
    }
}

fn is_confident_hypothesis(hypothesis: &LanguageHypothesis, counts: &ScriptCounts) -> bool {
    let alias = canonical_language_alias(&hypothesis.language);
    let primary = primary_subtag(&alias);
    let pure_ascii_latin = counts.latin > 0
        && counts.latin_non_ascii == 0
        && counts.han == 0
        && counts.kana == 0
        && counts.hangul == 0
        && counts.cyrillic == 0
        && counts.arabic == 0
        && counts.hebrew == 0
        && counts.thai == 0
        && counts.greek == 0
        && counts.devanagari == 0;
    if pure_ascii_latin && primary != "en" {
        let threshold = if counts.latin < 30 { 0.80 } else { 0.50 };
        hypothesis.confidence >= threshold
    } else {
        hypothesis.confidence >= HIGH_CONFIDENCE_THRESHOLD
    }
}

pub fn resolve_text_speech_language(
    sample: &str,
    hypotheses: &[LanguageHypothesis],
    voices: &[VoiceCandidate],
) -> Option<String> {
    let counts = count_scripts(sample);
    if counts.total_letters == 0 || voices.is_empty() {
        return None;
    }

    let mut ranked: Vec<&LanguageHypothesis> = hypotheses
        .iter()
        .filter(|h| {
            is_speakable_language_code(&h.language)
                && h.confidence.is_finite()
                && h.confidence > 0.0
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.confidence
            .total_cmp(&a.confidence)
            .then_with(|| a.language.cmp(&b.language))
    });

    let confident_ranked: Vec<&LanguageHypothesis> = ranked
        .iter()
        .copied()
        .filter(|h| is_confident_hypothesis(h, &counts))
        .collect();
    let top_high = confident_ranked.first().copied();
    let has_high_confidence = top_high.is_some();

    let mut candidates = Vec::new();

    // Protect CJK-Latin mixed prose: a Latin voice skips CJK characters, whereas
    // macOS CJK voices read embedded English terms naturally.
    let strong_kana =
        counts.kana >= 2 || (counts.kana >= 1 && counts.kana * 5 >= counts.total_letters);
    let strong_hangul =
        counts.hangul >= 2 || (counts.hangul >= 1 && counts.hangul * 5 >= counts.total_letters);
    let strong_han = counts.kana == 0
        && counts.hangul == 0
        && (counts.han >= 4
            || (counts.han >= 2 && counts.han * 10 >= counts.total_letters)
            || (counts.han >= 1 && counts.han * 5 >= counts.total_letters));

    if strong_kana
        && !top_high.is_some_and(|h| primary_subtag(&canonical_language_alias(&h.language)) == "ja")
    {
        push_candidate(&mut candidates, "ja".into());
    } else if strong_hangul
        && !top_high.is_some_and(|h| primary_subtag(&canonical_language_alias(&h.language)) == "ko")
    {
        push_candidate(&mut candidates, "ko".into());
    } else if strong_han && !top_high.is_some_and(|h| is_cjk_language(&h.language)) {
        let preferred = ranked
            .iter()
            .find(|h| is_chinese_language(&h.language))
            .map(|h| h.language.as_str())
            .unwrap_or("zh-CN");
        push_chinese_with_fallbacks(&mut candidates, preferred);
    }

    for hypothesis in confident_ranked {
        if is_chinese_language(&hypothesis.language) {
            push_chinese_with_fallbacks(&mut candidates, &hypothesis.language);
        } else {
            push_candidate(
                &mut candidates,
                format_resolved_language(&hypothesis.language),
            );
        }
    }

    if !has_high_confidence {
        if counts.kana > 0 {
            push_candidate(&mut candidates, "ja".into());
        } else if counts.hangul > 0 {
            push_candidate(&mut candidates, "ko".into());
        } else if counts.han > 0 {
            push_chinese_with_fallbacks(&mut candidates, "zh-CN");
        } else if counts.cyrillic > 0 {
            for hypothesis in ranked
                .iter()
                .copied()
                .filter(|h| h.confidence >= FALLBACK_CONFIDENCE_THRESHOLD)
            {
                push_candidate(
                    &mut candidates,
                    format_resolved_language(&hypothesis.language),
                );
            }
            push_candidate(&mut candidates, "ru".into());
            push_candidate(&mut candidates, "uk".into());
        } else if counts.arabic > 0 {
            push_candidate(&mut candidates, "ar".into());
        } else if counts.hebrew > 0 {
            push_candidate(&mut candidates, "he".into());
        } else if counts.thai > 0 {
            push_candidate(&mut candidates, "th".into());
        } else if counts.greek > 0 {
            push_candidate(&mut candidates, "el".into());
        } else if counts.devanagari > 0 {
            push_candidate(&mut candidates, "hi".into());
        } else if counts.latin > 0 {
            if counts.latin_non_ascii > 0 {
                for hypothesis in ranked.iter().copied().filter(|h| {
                    h.confidence >= FALLBACK_CONFIDENCE_THRESHOLD && !is_cjk_language(&h.language)
                }) {
                    push_candidate(
                        &mut candidates,
                        format_resolved_language(&hypothesis.language),
                    );
                }
            }
            push_candidate(&mut candidates, "en".into());
        }
    }

    candidates
        .into_iter()
        .find(|code| select_best_voice(code, voices).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(id: &str, lang: &str, quality: i64) -> VoiceCandidate {
        VoiceCandidate {
            identifier: id.into(),
            language: lang.into(),
            name: id.into(),
            quality,
            is_novelty: false,
            is_personal: false,
        }
    }

    #[test]
    fn speech_rate_validation_and_mapping_stays_within_bounds() {
        for rate in SPEECH_RATES {
            assert!(is_valid_speech_rate(rate));
            assert_eq!(normalize_speech_rate(Some(rate)), *rate);
        }
        assert!(!is_valid_speech_rate("2.0"));
        assert!(!is_valid_speech_rate(""));
        assert_eq!(normalize_speech_rate(Some("bad")), "1.0");
        assert_eq!(normalize_speech_rate(None), "1.0");

        let slow = av_speech_rate("0.75", 0.0, 0.5, 1.0);
        let normal = av_speech_rate("1.0", 0.0, 0.5, 1.0);
        let fast = av_speech_rate("1.5", 0.0, 0.5, 1.0);
        assert!(slow < normal && normal < fast);
        assert!((normal - 0.5).abs() < f32::EPSILON);
        assert!(fast <= 1.0 && slow >= 0.0);
    }

    #[test]
    fn voice_selection_prefers_premium_then_enhanced_then_compact_over_eloquence() {
        let voices = vec![
            voice("com.apple.eloquence.en-US.Reed", "en-US", 1),
            voice("com.apple.voice.compact.en-US.Samantha", "en-US", 1),
            voice("com.apple.voice.enhanced.en-GB.Daniel", "en-GB", 2),
            voice("com.apple.voice.premium.en-US.Zoe", "en-US", 3),
        ];
        assert_eq!(
            select_best_voice("en", &voices).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.premium.en-US.Zoe")
        );

        let without_premium = &voices[..3];
        assert_eq!(
            select_best_voice("en", without_premium).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.enhanced.en-GB.Daniel")
        );

        let only_default = &voices[..2];
        assert_eq!(
            select_best_voice("en", only_default).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.compact.en-US.Samantha")
        );
    }

    #[test]
    fn voice_selection_keeps_chinese_variants_distinct_and_filters_novelty() {
        let voices = vec![
            voice("com.apple.voice.premium.zh-HK.Sinji", "zh-HK", 3),
            voice("com.apple.voice.enhanced.zh-TW.Meijia", "zh-TW", 2),
            voice("com.apple.voice.compact.zh-CN.Tingting", "zh-CN", 1),
            VoiceCandidate {
                identifier: "com.apple.speech.synthesis.voice.Zarvox".into(),
                language: "en-US".into(),
                name: "Zarvox".into(),
                quality: 3,
                is_novelty: true,
                is_personal: false,
            },
        ];
        assert_eq!(
            select_best_voice("zh-CN", &voices).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.compact.zh-CN.Tingting")
        );
        assert_eq!(
            select_best_voice("zh-TW", &voices).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.enhanced.zh-TW.Meijia")
        );
        assert_eq!(
            select_best_voice("yue", &voices).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.premium.zh-HK.Sinji")
        );
        assert!(select_best_voice("en", &voices).is_none());
        assert!(select_best_voice("auto", &voices).is_none());
        assert!(select_best_voice("mul", &voices).is_none());
        assert!(select_best_voice("und", &voices).is_none());
        assert!(select_best_voice("la", &voices).is_none());
    }

    #[test]
    fn voice_selection_handles_aliases_and_specific_regions() {
        let voices = vec![
            voice("com.apple.voice.compact.he-IL.Carmit", "he-IL", 1),
            voice("com.apple.voice.compact.nb-NO.Nora", "nb-NO", 1),
            voice("com.apple.voice.enhanced.pt-BR.Luciana", "pt-BR", 2),
            voice("com.apple.voice.compact.pt-PT.Joana", "pt-PT", 1),
        ];
        assert_eq!(
            select_best_voice("iw", &voices).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.compact.he-IL.Carmit")
        );
        assert_eq!(
            select_best_voice("no", &voices).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.compact.nb-NO.Nora")
        );
        assert_eq!(
            select_best_voice("pt", &voices).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.enhanced.pt-BR.Luciana")
        );
        assert_eq!(
            select_best_voice("pt-PT", &voices).map(|v| v.identifier.as_str()),
            Some("com.apple.voice.compact.pt-PT.Joana")
        );
    }

    #[test]
    fn split_speech_chunks_preserves_content_and_bounds_chunk_size() {
        assert!(split_speech_chunks("   \n\t\n  ").is_empty());
        assert_eq!(
            split_speech_chunks("Hello world.\n\nSecond paragraph."),
            vec!["Hello world.", "Second paragraph."]
        );

        let long_cjk = "这是一段用于测试分段朗读的中文句子。".repeat(45);
        let chunks = split_speech_chunks(&long_cjk);
        assert!(chunks.len() >= 2);
        for chunk in &chunks {
            assert!(!chunk.is_empty());
            assert!(chunk.chars().count() <= CHUNK_HARD_LIMIT_CHARS);
        }

        let unbroken = "a".repeat(1200);
        let hard_chunks = split_speech_chunks(&unbroken);
        assert_eq!(hard_chunks.iter().map(|c| c.len()).sum::<usize>(), 1200);
        assert!(hard_chunks
            .iter()
            .all(|chunk| chunk.chars().count() <= CHUNK_HARD_LIMIT_CHARS));
    }

    #[test]
    fn speech_language_sample_collapses_whitespace_and_bounds_length() {
        assert_eq!(speech_language_sample("   \n\t  "), "");
        assert_eq!(
            speech_language_sample("  Hello\n\n   world\t!  "),
            "Hello world !"
        );
        let long = "你好世界 ".repeat(200);
        let sample = speech_language_sample(&long);
        assert!(sample.chars().count() <= LANGUAGE_SAMPLE_MAX_CHARS);
        assert!(!sample.ends_with(' '));
    }

    #[test]
    fn resolve_text_speech_language_handles_nl_mixed_cjk_short_text_and_voice_availability() {
        let voices = vec![
            voice("com.apple.voice.premium.en-US.Zoe", "en-US", 3),
            voice("com.apple.voice.enhanced.zh-CN.Tingting", "zh-CN", 2),
            voice("com.apple.voice.enhanced.zh-TW.Meijia", "zh-TW", 2),
            voice("com.apple.voice.enhanced.ja-JP.Kyoko", "ja-JP", 2),
            voice("com.apple.voice.enhanced.ko-KR.Yuna", "ko-KR", 2),
            voice("com.apple.voice.compact.ru-RU.Milena", "ru-RU", 1),
        ];
        let hyp = |language: &str, confidence: f64| LanguageHypothesis {
            language: language.into(),
            confidence,
        };

        // Pure English & Chinese.
        assert_eq!(
            resolve_text_speech_language("Hello world.", &[hyp("en", 0.99)], &voices).as_deref(),
            Some("en")
        );
        assert_eq!(
            resolve_text_speech_language("今天天气很好", &[hyp("zh-Hans", 0.99)], &voices)
                .as_deref(),
            Some("zh-CN")
        );
        assert_eq!(
            resolve_text_speech_language("今天天氣很好", &[hyp("zh-Hant", 0.98)], &voices)
                .as_deref(),
            Some("zh-TW")
        );

        // Traditional Chinese falls back to Simplified Chinese when only zh-CN voice is installed.
        let zh_cn_only = vec![voice("com.apple.voice.enhanced.zh-CN.Tingting", "zh-CN", 2)];
        assert_eq!(
            resolve_text_speech_language("今天天氣很好", &[hyp("zh-Hant", 0.98)], &zh_cn_only)
                .as_deref(),
            Some("zh-CN")
        );

        // Mixed Chinese + English where NL leans English still selects Chinese voice.
        assert_eq!(
            resolve_text_speech_language(
                "在 Rust 中使用 AVSpeechSynthesizer 实现离线 TTS",
                &[hyp("en", 0.62), hyp("zh-Hans", 0.35)],
                &voices
            )
            .as_deref(),
            Some("zh-CN")
        );
        assert_eq!(
            resolve_text_speech_language(
                "使用 TypeScript 開發桌面應用",
                &[hyp("en", 0.55), hyp("zh-Hant", 0.42)],
                &voices
            )
            .as_deref(),
            Some("zh-TW")
        );

        // Pure-kanji Japanese recognized as ja keeps ja instead of being forced to zh-CN.
        assert_eq!(
            resolve_text_speech_language(
                "東京都渋谷区",
                &[hyp("ja", 0.72), hyp("zh-Hans", 0.26)],
                &voices
            )
            .as_deref(),
            Some("ja")
        );

        // Mixed Japanese/Korean with English prefers ja/ko over English.
        assert_eq!(
            resolve_text_speech_language("Reactでアプリを作る", &[hyp("en", 0.6)], &voices)
                .as_deref(),
            Some("ja")
        );
        assert_eq!(
            resolve_text_speech_language("TypeScript로 개발하기", &[hyp("en", 0.6)], &voices)
                .as_deref(),
            Some("ko")
        );

        // Very short text with no confident NL hypothesis falls back by script.
        assert_eq!(
            resolve_text_speech_language("OK", &[], &voices).as_deref(),
            Some("en")
        );
        assert_eq!(
            resolve_text_speech_language("你好", &[], &voices).as_deref(),
            Some("zh-CN")
        );
        assert_eq!(
            resolve_text_speech_language("こんにちは", &[], &voices).as_deref(),
            Some("ja")
        );
        assert_eq!(
            resolve_text_speech_language("안녕", &[], &voices).as_deref(),
            Some("ko")
        );
        assert_eq!(
            resolve_text_speech_language("Привет", &[], &voices).as_deref(),
            Some("ru")
        );

        // Short pure-ASCII English containing a proper noun stays English when NL only guesses
        // a non-English Latin language with moderate confidence; diacritics still trust NL.
        let voices_with_pl = [
            voices.as_slice(),
            &[voice("com.apple.voice.compact.pl-PL.Zosia", "pl-PL", 1)],
        ]
        .concat();
        assert_eq!(
            resolve_text_speech_language(
                "Hello Nami world",
                &[hyp("pl", 0.58), hyp("en", 0.32)],
                &voices_with_pl
            )
            .as_deref(),
            Some("en")
        );
        assert_eq!(
            resolve_text_speech_language("Dzień dobry", &[hyp("pl", 0.58)], &voices_with_pl)
                .as_deref(),
            Some("pl")
        );

        // High-confidence French without an installed French voice returns None instead of English.
        assert_eq!(
            resolve_text_speech_language("Bonjour tout le monde", &[hyp("fr", 0.98)], &voices),
            None
        );

        // Symbols / digits / empty / no voices return None.
        assert_eq!(
            resolve_text_speech_language("123456 --- 😀", &[], &voices),
            None
        );
        assert_eq!(
            resolve_text_speech_language("Hello", &[hyp("en", 0.99)], &[]),
            None
        );
    }
}
