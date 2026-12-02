use reqwest::Url;
use std::fmt::Write as _;

pub const TEXT_SUBTYPE_LINK: &str = "link";
pub const TEXT_SUBTYPE_EMAIL: &str = "email";
pub const TEXT_SUBTYPE_COLOR: &str = "color";

const MAX_LINK_OR_EMAIL_UTF16: usize = 4096;

/// Curated conflict-free public web TLDs allowed for scheme-less bare domains
/// (e.g. `github.com`, `claude.ai/chat`, `web.dev`, `google.co.jp`).
///
/// Intentionally excludes TLDs that collide with common file extensions
/// (`.md`, `.py`, `.rs`, `.sh`, `.pl`, `.cc`, `.so`, `.ml`, `.zip`, `.mov`, `.app`, `.pub`)
/// or frequent code member names (`.id`, `.in`, `.is`, `.it`, `.at`, `.to`, `.do`, `.by`,
/// `.name`, `.info`, `.host`, `.run`, `.top`, `.link`, `.page`, `.store`, `.email`).
/// Those domains remain recognized whenever written with `http(s)://`, `ftp(s)://`, or `www.`.
const BARE_DOMAIN_TLDS: &[&str] = &[
    // Sorted alphabetically for binary_search.
    "ae", "aero", "ai", "asia", "au", "biz", "blog", "br", "ca", "ch", "cloud", "cn", "co", "com",
    "coop", "cz", "de", "dev", "dk", "edu", "es", "eu", "fi", "fm", "fr", "fyi", "gg", "gl", "gov",
    "gr", "hk", "hu", "icu", "il", "im", "io", "jp", "kr", "li", "lol", "lu", "ly", "me", "moe",
    "museum", "mx", "net", "news", "nl", "nu", "nz", "online", "org", "pro", "pt", "ro", "ru",
    "se", "sg", "shop", "site", "su", "tech", "tr", "tv", "tw", "ua", "uk", "us", "vc", "vip",
    "wiki", "ws", "wtf", "xyz", "za",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedLink {
    pub url: Url,
    pub scheme: &'static str,
    pub canonical_host: String,
    pub http_previewable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedEmail {
    pub local: String,
    pub domain: String,
    pub mailto_url: Url,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassifiedText {
    Link(ParsedLink),
    Email(ParsedEmail),
    Color,
}

impl ClassifiedText {
    pub fn subtype(&self) -> &'static str {
        match self {
            Self::Link(_) => TEXT_SUBTYPE_LINK,
            Self::Email(_) => TEXT_SUBTYPE_EMAIL,
            Self::Color => TEXT_SUBTYPE_COLOR,
        }
    }
}

fn is_edge_noise(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}'
        )
}

/// Trims leading and trailing whitespace plus invisible copy-noise characters
/// (BOM and zero-width formatters) without mutating stored text.
pub fn trim_classify_noise(raw: &str) -> &str {
    raw.trim_matches(is_edge_noise)
}

/// Classifies a `kind = "text"` clipboard payload into its mutually exclusive
/// structured classification (`Link`, `Email`, or `Color`), or `None` for ordinary text.
///
/// Rules mirror `src/clipboard/textClassify.ts` so backend SQL filtering, open targets,
/// link previews, and frontend L1/detail presentation stay in exact agreement.
pub fn classify_text(raw: &str) -> Option<ClassifiedText> {
    let trimmed = trim_classify_noise(raw);
    if trimmed.is_empty() {
        return None;
    }
    if let Some(link) = parse_link_trimmed(trimmed) {
        return Some(ClassifiedText::Link(link));
    }
    if let Some(email) = parse_email_trimmed(trimmed) {
        return Some(ClassifiedText::Email(email));
    }
    if is_color(trimmed) {
        return Some(ClassifiedText::Color);
    }
    None
}

/// Classifies a `kind = "text"` clipboard payload into its mutually exclusive
/// content subtype (`"link"`, `"email"`, or `"color"`), or `None` for ordinary text.
pub fn classify_text_subtype(text: &str) -> Option<&'static str> {
    classify_text(text).map(|item| item.subtype())
}

pub fn parse_link(raw: &str) -> Option<ParsedLink> {
    let trimmed = trim_classify_noise(raw);
    if trimmed.is_empty() {
        return None;
    }
    parse_link_trimmed(trimmed)
}

pub fn parse_email(raw: &str) -> Option<ParsedEmail> {
    let trimmed = trim_classify_noise(raw);
    if trimmed.is_empty() {
        return None;
    }
    parse_email_trimmed(trimmed)
}

fn parse_decimal(token: &str) -> Option<f64> {
    let body = token
        .strip_prefix('+')
        .or_else(|| token.strip_prefix('-'))
        .unwrap_or(token);
    if body.is_empty() || !body.is_ascii() {
        return None;
    }
    let mut saw_dot = false;
    let mut saw_digit = false;
    for byte in body.bytes() {
        if byte.is_ascii_digit() {
            saw_digit = true;
        } else if byte == b'.' && !saw_dot {
            saw_dot = true;
        } else {
            return None;
        }
    }
    if !saw_digit {
        return None;
    }
    token.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn parse_bounded_number(token: &str, min: f64, max: f64) -> Option<f64> {
    parse_decimal(token).filter(|&value| value >= min && value <= max)
}

fn parse_bounded_percent(token: &str, min: f64, max: f64) -> Option<f64> {
    token
        .strip_suffix('%')
        .and_then(|number| parse_bounded_number(number, min, max))
}

fn parse_alpha(token: &str) -> bool {
    parse_bounded_percent(token, 0.0, 100.0).is_some()
        || parse_bounded_number(token, 0.0, 1.0).is_some()
}

fn parse_angle(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    let number = lower
        .strip_suffix("turn")
        .or_else(|| lower.strip_suffix("grad"))
        .or_else(|| lower.strip_suffix("deg"))
        .or_else(|| lower.strip_suffix("rad"))
        .unwrap_or(&lower);
    parse_decimal(number).is_some()
}

fn split_color_args(inner: &str) -> Option<([&str; 3], Option<&str>)> {
    if inner.contains(',') {
        if inner.contains('/') {
            return None;
        }
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if (parts.len() != 3 && parts.len() != 4) || parts.iter().any(|part| part.is_empty()) {
            return None;
        }
        return Some(([parts[0], parts[1], parts[2]], parts.get(3).copied()));
    }
    let (left, alpha) = match inner.split_once('/') {
        Some((left, right)) => {
            if right.contains('/') {
                return None;
            }
            let alpha = right.trim();
            if alpha.is_empty() || alpha.chars().any(char::is_whitespace) {
                return None;
            }
            (left, Some(alpha))
        }
        None => (inner, None),
    };
    let channels: Vec<&str> = left.split_whitespace().collect();
    if channels.len() != 3 {
        return None;
    }
    Some(([channels[0], channels[1], channels[2]], alpha))
}

fn is_color(value: &str) -> bool {
    if value.len() < 4 || value.len() > 96 || !value.is_ascii() {
        return false;
    }
    if value.bytes().any(|byte| byte == b'\r' || byte == b'\n') {
        return false;
    }
    if let Some(hex) = value.strip_prefix('#') {
        if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return false;
        }
        // Avoid 4-digit numeric references such as #2026 or #8080 unless hex letters appear.
        if hex.len() == 4 && hex.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        return true;
    }

    let Some(open) = value.find('(') else {
        return false;
    };
    let Some(raw_inner) = value[open + 1..].strip_suffix(')') else {
        return false;
    };
    if raw_inner.contains('(') || raw_inner.contains(')') {
        return false;
    }
    let func = value[..open].to_ascii_lowercase();
    if !matches!(func.as_str(), "rgb" | "rgba" | "hsl" | "hsla" | "oklch") {
        return false;
    }
    let inner = raw_inner.trim();
    if inner.is_empty() {
        return false;
    }
    let Some((channels, alpha)) = split_color_args(inner) else {
        return false;
    };
    if let Some(alpha_token) = alpha {
        if !parse_alpha(alpha_token) {
            return false;
        }
    }

    match func.as_str() {
        "rgb" | "rgba" => {
            channels
                .iter()
                .all(|token| parse_bounded_number(token, 0.0, 255.0).is_some())
                || channels
                    .iter()
                    .all(|token| parse_bounded_percent(token, 0.0, 100.0).is_some())
        }
        "hsl" | "hsla" => {
            parse_angle(channels[0])
                && parse_bounded_percent(channels[1], 0.0, 100.0).is_some()
                && parse_bounded_percent(channels[2], 0.0, 100.0).is_some()
        }
        "oklch" => {
            !inner.contains(',')
                && (parse_bounded_percent(channels[0], 0.0, 100.0).is_some()
                    || parse_bounded_number(channels[0], 0.0, 1.0).is_some())
                && (parse_bounded_percent(channels[1], 0.0, 100.0).is_some()
                    || parse_bounded_number(channels[1], 0.0, 1.0).is_some())
                && parse_angle(channels[2])
        }
        _ => false,
    }
}

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn valid_single_token_bounds(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LINK_OR_EMAIL_UTF16 * 4
        && value.encode_utf16().count() <= MAX_LINK_OR_EMAIL_UTF16
        && !value.contains('\\')
        && !value.chars().any(|ch| {
            ch.is_control() || ch.is_whitespace() || matches!(ch, '\u{2028}' | '\u{2029}')
        })
}

fn has_valid_link_syntax(value: &str) -> bool {
    let Some(first) = value.chars().next() else {
        return false;
    };
    if matches!(
        first,
        '(' | '[' | '{' | '\'' | '"' | '‘' | '“' | '《' | '【'
    ) {
        return false;
    }
    let Some(last) = value.chars().next_back() else {
        return false;
    };
    if matches!(
        last,
        ',' | ';'
            | '\''
            | '"'
            | '。'
            | '、'
            | '，'
            | '；'
            | '：'
            | '”'
            | '’'
            | '》'
            | '】'
            | '？'
            | '！'
    ) {
        return false;
    }
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    for ch in value.chars() {
        if matches!(ch, '<' | '>' | '"' | '`') {
            return false;
        }
        match ch {
            '(' => paren_depth += 1,
            ')' => {
                if paren_depth == 0 {
                    return false;
                }
                paren_depth -= 1;
            }
            '[' => bracket_depth += 1,
            ']' => {
                if bracket_depth == 0 {
                    return false;
                }
                bracket_depth -= 1;
            }
            _ => {}
        }
    }
    paren_depth == 0 && bracket_depth == 0
}

fn is_strict_ipv4_literal(host: &str) -> bool {
    let mut count = 0usize;
    for part in host.split('.') {
        count += 1;
        if count > 4
            || part.is_empty()
            || part.len() > 3
            || !part.bytes().all(|b| b.is_ascii_digit())
        {
            return false;
        }
        if part.len() > 1 && part.starts_with('0') {
            return false;
        }
        if part.parse::<u8>().is_err() {
            return false;
        }
    }
    count == 4
}

fn looks_like_numeric_or_hex_ip(host: &str) -> bool {
    !host.is_empty()
        && host.split('.').all(|part| {
            !part.is_empty()
                && (part.bytes().all(|b| b.is_ascii_digit())
                    || ((part.starts_with("0x") || part.starts_with("0X"))
                        && part.len() > 2
                        && part[2..].bytes().all(|b| b.is_ascii_hexdigit())))
        })
}

fn is_valid_ascii_dns_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn is_valid_punycode_tld(label: &str) -> bool {
    label.len() >= 6
        && label.len() <= 63
        && starts_with_ignore_ascii_case(label, "xn--")
        && is_valid_ascii_dns_label(label)
        && label[4..].bytes().any(|b| b.is_ascii_alphanumeric())
}

fn is_valid_alpha_or_punycode_tld(label: &str) -> bool {
    ((2..=24).contains(&label.len()) && label.bytes().all(|b| b.is_ascii_alphabetic()))
        || is_valid_punycode_tld(label)
}

fn is_bare_domain_tld(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    BARE_DOMAIN_TLDS.binary_search(&lower.as_str()).is_ok() || is_valid_punycode_tld(&lower)
}

fn is_valid_ascii_domain(host: &str) -> bool {
    if host.is_empty()
        || host.len() > 253
        || !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
    {
        return false;
    }
    let mut last_label = "";
    for label in host.split('.') {
        if !is_valid_ascii_dns_label(label) {
            return false;
        }
        last_label = label;
    }
    is_valid_alpha_or_punycode_tld(last_label)
}

fn parse_port(port_str: &str) -> Option<u16> {
    if port_str.is_empty() || port_str.len() > 5 || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    port_str.parse::<u16>().ok().filter(|&port| port > 0)
}

fn has_invalid_raw_host_shape(raw_host: &str) -> bool {
    raw_host.contains('_')
        || raw_host.starts_with('.')
        || raw_host.ends_with('.')
        || raw_host.contains("..")
}

fn parse_uncredentialed_url(candidate: &str) -> Option<(Url, String)> {
    let url = Url::parse(candidate).ok()?;
    if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let canonical_host = url.host_str()?.to_ascii_lowercase();
    Some((url, canonical_host))
}

fn split_authority_host_port(authority: &str) -> Option<(&str, Option<u16>)> {
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    if authority.starts_with('[') {
        let close = authority.find(']')?;
        let host = &authority[..=close];
        let rest = &authority[close + 1..];
        if rest.is_empty() {
            return Some((host, None));
        }
        return Some((host, Some(parse_port(rest.strip_prefix(':')?)?)));
    }
    if let Some((host, port_str)) = authority.split_once(':') {
        if host.is_empty() {
            return None;
        }
        return Some((host, Some(parse_port(port_str)?)));
    }
    Some((authority, None))
}

fn explicit_link_scheme(value: &str) -> Option<(&'static str, usize)> {
    for (prefix, scheme) in [
        ("https://", "https"),
        ("http://", "http"),
        ("ftps://", "ftps"),
        ("ftp://", "ftp"),
    ] {
        if starts_with_ignore_ascii_case(value, prefix) {
            return Some((scheme, prefix.len()));
        }
    }
    None
}

fn parse_link_trimmed(value: &str) -> Option<ParsedLink> {
    if !valid_single_token_bounds(value) || !has_valid_link_syntax(value) {
        return None;
    }

    if let Some((scheme, scheme_end)) = explicit_link_scheme(value) {
        let after_scheme = &value[scheme_end..];
        if after_scheme.is_empty() || after_scheme.starts_with('/') {
            return None;
        }
        let authority_end = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let (raw_host, port) = split_authority_host_port(&after_scheme[..authority_end])?;
        if has_invalid_raw_host_shape(raw_host) {
            return None;
        }

        let is_ipv6 = raw_host.starts_with('[');
        let is_ipv4 = !is_ipv6 && is_strict_ipv4_literal(raw_host);
        if !is_ipv6 && !is_ipv4 && looks_like_numeric_or_hex_ip(raw_host) {
            return None;
        }

        let (url, canonical_host) = parse_uncredentialed_url(value)?;
        if is_ipv6 {
            if !canonical_host.starts_with('[') || !canonical_host.ends_with(']') {
                return None;
            }
        } else if is_ipv4 {
            if canonical_host != raw_host {
                return None;
            }
        } else if canonical_host == "localhost" {
            // Valid loopback host.
        } else if canonical_host.contains('.') {
            if !is_valid_ascii_domain(&canonical_host) {
                return None;
            }
        } else {
            // Single-label intranet host requires an explicit port (e.g. `http://intranet:8080/health`).
            if port.is_none()
                || !is_valid_ascii_dns_label(&canonical_host)
                || canonical_host.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
        }

        return Some(ParsedLink {
            url,
            scheme,
            canonical_host,
            http_previewable: matches!(scheme, "http" | "https"),
        });
    }

    // Reject protocol-relative `//...` and arbitrary unknown schemes (`javascript:`, `obsidian://`, etc.).
    if value.starts_with('/') || value.starts_with('.') {
        return None;
    }
    let authority_end = value.find(['/', '?', '#']).unwrap_or(value.len());
    let (raw_host, _port) = split_authority_host_port(&value[..authority_end])?;
    if raw_host.starts_with('[')
        || has_invalid_raw_host_shape(raw_host)
        || !raw_host.contains('.')
        || looks_like_numeric_or_hex_ip(raw_host)
    {
        return None;
    }

    let is_www = starts_with_ignore_ascii_case(raw_host, "www.");
    if is_www && !raw_host[4..].contains('.') {
        return None;
    }

    let (url, canonical_host) = parse_uncredentialed_url(&format!("https://{value}"))?;
    if !is_valid_ascii_domain(&canonical_host) {
        return None;
    }

    if is_www {
        if !canonical_host
            .strip_prefix("www.")
            .is_some_and(|rest| rest.contains('.'))
        {
            return None;
        }
    } else if !is_bare_domain_tld(canonical_host.rsplit('.').next()?) {
        return None;
    }

    Some(ParsedLink {
        url,
        scheme: "https",
        canonical_host,
        http_previewable: true,
    })
}

fn parse_email_trimmed(value: &str) -> Option<ParsedEmail> {
    if !valid_single_token_bounds(value) {
        return None;
    }
    let (has_mailto, address) = if starts_with_ignore_ascii_case(value, "mailto:") {
        let rest = &value[7..];
        if rest.is_empty() || rest.starts_with('/') {
            return None;
        }
        (true, rest)
    } else {
        (false, value)
    };

    let (local, domain) = address.split_once('@')?;
    if local.is_empty()
        || domain.contains('@')
        || local.len() > 64
        || domain.len() > 253
        || !domain.contains('.')
    {
        return None;
    }
    if has_mailto && (local.contains('?') || local.contains('#')) {
        return None;
    }
    if !local.split('.').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&byte))
    }) {
        return None;
    }
    if !is_valid_ascii_domain(domain) {
        return None;
    }

    let mut encoded = String::with_capacity(local.len());
    for byte in local.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    let mailto_url = Url::parse(&format!("mailto:{encoded}@{domain}")).ok()?;
    Some(ParsedEmail {
        local: local.to_owned(),
        domain: domain.to_owned(),
        mailto_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct GoldenFile {
        cases: Vec<GoldenCase>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct GoldenCase {
        input: String,
        subtype: Option<String>,
        open_target: Option<String>,
        http_previewable: bool,
        canonical_host: Option<String>,
    }

    #[test]
    fn bare_domain_tlds_table_is_sorted_and_excludes_conflicting_extensions() {
        assert!(BARE_DOMAIN_TLDS.windows(2).all(|pair| pair[0] < pair[1]));
        for blocked in [
            "app", "at", "be", "by", "cc", "do", "email", "host", "id", "in", "info", "is", "it",
            "link", "md", "ml", "mov", "my", "name", "no", "page", "pl", "pub", "py", "rs", "run",
            "sh", "so", "store", "to", "top", "zip",
        ] {
            assert!(
                BARE_DOMAIN_TLDS.binary_search(&blocked).is_err(),
                "{blocked} must stay excluded from bare-domain TLDs"
            );
        }
    }

    #[test]
    fn golden_classification_matrix_matches_rust_classifier() {
        let fixture: GoldenFile = serde_json::from_str(include_str!(
            "../../../tests/fixtures/clipboard-text-classification.json"
        ))
        .expect("golden fixture JSON must parse");
        assert!(!fixture.cases.is_empty());
        for case in &fixture.cases {
            let classified = classify_text(&case.input);
            let actual_subtype = classified.as_ref().map(|item| item.subtype());
            assert_eq!(
                actual_subtype,
                case.subtype.as_deref(),
                "subtype mismatch for {:?}",
                case.input
            );
            let open_target = crate::clipboard::open_target::resolve("text", &case.input, None)
                .expect("resolve must succeed")
                .map(|target| target.kind());
            assert_eq!(
                open_target,
                case.open_target.as_deref(),
                "openTarget mismatch for {:?}",
                case.input
            );
            match &classified {
                Some(ClassifiedText::Link(link)) => {
                    assert_eq!(
                        link.http_previewable, case.http_previewable,
                        "httpPreviewable mismatch for {:?}",
                        case.input
                    );
                    if let Some(expected_host) = case.canonical_host.as_deref() {
                        assert_eq!(
                            link.canonical_host, expected_host,
                            "canonicalHost mismatch for {:?}",
                            case.input
                        );
                    }
                }
                _ => {
                    assert!(
                        !case.http_previewable,
                        "non-link case {:?} cannot be httpPreviewable",
                        case.input
                    );
                }
            }
        }
    }

    #[test]
    fn classifies_colors_and_rejects_numeric_references() {
        for valid in [
            "#fff",
            "  #123a  ",
            "#FF6B00",
            "#11223344",
            "rgb(255, 0, 128)",
            "rgba(255, 0, 128, 0.5)",
            "rgb(255 0 128 / 50%)",
            "rgb(100% 0% 50% / 0.25)",
            "hsl(210, 50%, 40%)",
            "hsla(210deg 50% 40% / 80%)",
            "hsl(.5turn 100% 50%)",
            "oklch(0.65 0.15 240)",
            "oklch(65% 20% 240deg / 50%)",
        ] {
            assert_eq!(classify_text_subtype(valid), Some("color"), "{valid}");
        }
        for invalid in [
            "#2026",
            "#8080",
            "#12",
            "#12345",
            "#gggggg",
            "rgb(256, 0, 0)",
            "rgb(255, 0, 50%)",
            "rgb(255, 0, 0 / 0.5)",
            "hsl(210, 50, 40%)",
            "oklch(0.65, 0.15, 240)",
            "oklch(1.5 0.15 240)",
            "rgb(255, 0, 0)\nextra",
            "red",
        ] {
            assert_eq!(classify_text_subtype(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn rejects_relative_and_absolute_paths_from_text_subtype() {
        for path in [
            "/Users/apple/Work/Nami",
            "~/Desktop/notes.md",
            "./src/main.rs",
            "../Cargo.toml",
            "src/clipboard/classify.rs",
        ] {
            assert_eq!(classify_text_subtype(path), None, "{path}");
        }
    }
}
