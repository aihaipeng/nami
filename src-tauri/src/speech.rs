use serde::{Deserialize, Serialize};

pub const DEFAULT_SPEECH_RATE: &str = "1.0";
pub const SPEECH_RATES: &[&str] = &["0.75", "0.9", "1.0", "1.15", "1.3", "1.5"];
pub const MAX_SPEECH_UTF16_LEN: usize = 100_000;
const CHUNK_TARGET_CHARS: usize = 400;
const CHUNK_HARD_LIMIT_CHARS: usize = 550;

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
}
