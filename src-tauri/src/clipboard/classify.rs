use reqwest::Url;
use std::fmt::Write as _;

pub const TEXT_SUBTYPE_LINK: &str = "link";
pub const TEXT_SUBTYPE_EMAIL: &str = "email";
pub const TEXT_SUBTYPE_COLOR: &str = "color";

pub(crate) const MAX_LINK_OR_EMAIL_UTF16: usize = 4096;
// A UTF-16 code unit accounts for at most three bytes in UTF-8.
pub(crate) const MAX_LINK_OR_EMAIL_UTF8_BYTES: usize = MAX_LINK_OR_EMAIL_UTF16 * 3;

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

fn is_zero_width_noise(ch: char) -> bool {
    matches!(
        ch,
        '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}'
    )
}

fn is_edge_noise(ch: char) -> bool {
    ch.is_whitespace() || is_zero_width_noise(ch)
}

// Skip long runs of ASCII padding a cache line at a time. Only space bytes
// are removed here, so both slice boundaries remain valid UTF-8.
const SPACE_BLOCK: [u8; 64] = [b' '; 64];

pub fn trim_start_classify_noise(mut raw: &str) -> &str {
    while raw.as_bytes().starts_with(&SPACE_BLOCK) {
        raw = &raw[SPACE_BLOCK.len()..];
    }
    raw.trim_start_matches(is_edge_noise)
}

/// Trims leading and trailing whitespace plus invisible copy-noise characters
/// (BOM and zero-width formatters) without mutating stored text.
pub fn trim_classify_noise(raw: &str) -> &str {
    let mut rest = trim_start_classify_noise(raw);
    while rest.as_bytes().ends_with(&SPACE_BLOCK) {
        rest = &rest[..rest.len() - SPACE_BLOCK.len()];
    }
    rest.trim_end_matches(is_edge_noise)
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
    if body.is_empty() || !body.is_ascii() || body.ends_with('.') {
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

fn is_yyyymmdd_date_hex(hex: &str) -> bool {
    if hex.len() != 8 || !hex.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let Ok(year) = hex[0..4].parse::<u16>() else {
        return false;
    };
    let Ok(month) = hex[4..6].parse::<u8>() else {
        return false;
    };
    let Ok(day) = hex[6..8].parse::<u8>() else {
        return false;
    };
    (1900..=2199).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn is_color(value: &str) -> bool {
    if value.len() < 4 || value.len() > 96 || !value.is_ascii() {
        return false;
    }
    if value
        .bytes()
        .any(|byte| (byte < 0x20 && byte != b'\t') || byte == 0x7f)
    {
        return false;
    }
    if let Some(hex) = value.strip_prefix('#') {
        let bytes = hex.as_bytes();
        if !matches!(bytes.len(), 3 | 4 | 6 | 8) || !bytes.iter().all(u8::is_ascii_hexdigit) {
            return false;
        }
        // 3-digit all-numeric hex: allow only monochrome shorthand grays (#000..#999)
        // to avoid false positives on issue/PR/HTTP numbers such as #123 or #404.
        if bytes.len() == 3 && bytes.iter().all(u8::is_ascii_digit) {
            return bytes[0] == bytes[1] && bytes[1] == bytes[2];
        }
        // Avoid 4-digit numeric references such as #2026 or #8080 unless hex letters appear.
        if bytes.len() == 4 && bytes.iter().all(u8::is_ascii_digit) {
            return false;
        }
        // Avoid 8-digit YYYYMMDD date tags such as #20261215 while keeping #00000080 / #11223344.
        if is_yyyymmdd_date_hex(hex) {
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
        && value.len() <= MAX_LINK_OR_EMAIL_UTF8_BYTES
        && (value.len() <= MAX_LINK_OR_EMAIL_UTF16
            || value.encode_utf16().count() <= MAX_LINK_OR_EMAIL_UTF16)
        && !value.contains('\\')
        && !value.chars().any(|ch| {
            ch.is_control()
                || ch.is_whitespace()
                || is_zero_width_noise(ch)
                || matches!(ch, '\u{2028}' | '\u{2029}')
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
    let mut brace_depth = 0usize;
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
            '{' => brace_depth += 1,
            '}' => {
                if brace_depth == 0 {
                    return false;
                }
                brace_depth -= 1;
            }
            _ => {}
        }
    }
    paren_depth == 0 && bracket_depth == 0 && brace_depth == 0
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
        && label[4..].bytes().any(|b| b.is_ascii_alphabetic())
}

fn is_valid_alpha_tld(label: &str) -> bool {
    (2..=24).contains(&label.len()) && label.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_valid_alpha_or_punycode_tld(label: &str) -> bool {
    is_valid_alpha_tld(label) || is_valid_punycode_tld(label)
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
    if raw_host.contains('_')
        || raw_host.starts_with('.')
        || raw_host.ends_with('.')
        || raw_host.contains("..")
        || raw_host
            .chars()
            .any(|ch| matches!(ch, '\u{3002}' | '\u{FF0E}' | '\u{FF61}'))
    {
        return true;
    }
    if !raw_host.starts_with('[') {
        if let Some((_, raw_tld)) = raw_host.rsplit_once('.') {
            if raw_tld
                .chars()
                .any(|ch| !ch.is_ascii() && !ch.is_alphabetic())
            {
                return true;
            }
        }
    }
    false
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
    for (prefix, scheme) in [("https://", "https"), ("http://", "http")] {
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

    // Without an explicit `http(s)://` scheme, only strict ASCII `www.` domains are accepted.
    // Bare domains without `www.` are intentionally treated as plain text to avoid false positives.
    if !starts_with_ignore_ascii_case(value, "www.") {
        return None;
    }
    let authority_end = value.find(['/', '?', '#']).unwrap_or(value.len());
    let (raw_host, _port) = split_authority_host_port(&value[..authority_end])?;
    let raw_tld = raw_host.rsplit('.').next()?;
    if !raw_host.is_ascii()
        || has_invalid_raw_host_shape(raw_host)
        || !starts_with_ignore_ascii_case(raw_host, "www.")
        || !raw_host[4..].contains('.')
        || looks_like_numeric_or_hex_ip(raw_host)
        || !is_valid_ascii_domain(raw_host)
        || !is_valid_alpha_tld(raw_tld)
        || is_non_public_tld(raw_tld)
    {
        return None;
    }

    let (url, canonical_host) = parse_uncredentialed_url(&format!("https://{value}"))?;
    if !is_valid_ascii_domain(&canonical_host)
        || !canonical_host
            .strip_prefix("www.")
            .is_some_and(|rest| rest.contains('.'))
        || !is_valid_alpha_tld(canonical_host.rsplit('.').next()?)
    {
        return None;
    }

    Some(ParsedLink {
        url,
        scheme: "https",
        canonical_host,
        http_previewable: true,
    })
}

const NON_EMAIL_TLDS: &[&str] = &[
    "aac",
    "alpha",
    "apk",
    "arpa",
    "avi",
    "avif",
    "bak",
    "beta",
    "bin",
    "bmp",
    "bz2",
    "canary",
    "cfg",
    "cjs",
    "class",
    "conf",
    "corp",
    "cpp",
    "cs",
    "css",
    "csv",
    "cts",
    "cxx",
    "dart",
    "deb",
    "dll",
    "dmg",
    "dng",
    "doc",
    "docx",
    "dylib",
    "env",
    "eps",
    "exe",
    "fig",
    "flac",
    "flv",
    "gif",
    "go",
    "graphql",
    "gz",
    "heic",
    "heif",
    "home",
    "hpp",
    "htm",
    "html",
    "icns",
    "ico",
    "img",
    "ini",
    "internal",
    "intranet",
    "invalid",
    "ipa",
    "iso",
    "jar",
    "java",
    "jpeg",
    "jpg",
    "js",
    "json",
    "jsonc",
    "jsonl",
    "jsx",
    "kt",
    "lan",
    "less",
    "local",
    "localdomain",
    "localhost",
    "lock",
    "log",
    "lua",
    "m4a",
    "map",
    "mjs",
    "mkv",
    "mov",
    "mp3",
    "mp4",
    "msi",
    "mts",
    "nightly",
    "ogg",
    "otf",
    "pdf",
    "php",
    "pkg",
    "plist",
    "png",
    "ppt",
    "pptx",
    "private",
    "prod",
    "proto",
    "psd",
    "pyc",
    "rar",
    "raw",
    "rb",
    "rc",
    "rpm",
    "rtf",
    "sass",
    "scala",
    "scss",
    "sketch",
    "slack",
    "snapshot",
    "sql",
    "staging",
    "svelte",
    "svg",
    "swift",
    "tar",
    "tgz",
    "tif",
    "tiff",
    "tmp",
    "toml",
    "ts",
    "tsv",
    "tsx",
    "ttf",
    "txt",
    "vue",
    "wasm",
    "wav",
    "webm",
    "webp",
    "wmv",
    "woff",
    "xd",
    "xls",
    "xlsx",
    "xml",
    "xz",
    "yaml",
    "yml",
    "zig",
    "zip",
    "zst",
];

const VERSIONED_FILE_COLLIDING_TLDS: &[&str] = &["ai", "md", "py", "rs", "sh", "so"];

fn ascii_lower_in_buf<'a>(s: &str, buf: &'a mut [u8; 63]) -> Option<&'a str> {
    let bytes = s.as_bytes();
    if bytes.len() > buf.len() {
        return None;
    }
    for (dst, &src) in buf.iter_mut().zip(bytes) {
        *dst = src.to_ascii_lowercase();
    }
    std::str::from_utf8(&buf[..bytes.len()]).ok()
}

fn is_non_public_tld(raw_tld: &str) -> bool {
    let mut tld_buf = [0u8; 63];
    let Some(tld) = ascii_lower_in_buf(raw_tld, &mut tld_buf) else {
        return true;
    };
    NON_EMAIL_TLDS.binary_search(&tld).is_ok()
}

fn is_non_email_bare_domain(domain: &str) -> bool {
    let Some(raw_tld) = domain.rsplit('.').next() else {
        return true;
    };
    let mut tld_buf = [0u8; 63];
    let Some(tld) = ascii_lower_in_buf(raw_tld, &mut tld_buf) else {
        return true;
    };
    if NON_EMAIL_TLDS.binary_search(&tld).is_ok() {
        return true;
    }
    let Some((first, rest)) = domain.split_once('.') else {
        return true;
    };
    if rest.contains('.') {
        return false;
    }
    // Reject Retina asset scale suffixes such as `logo@2x.ai` or `sprite@4x.io`.
    if first.len() == 2
        && matches!(first.as_bytes()[0], b'1'..=b'9')
        && first.as_bytes()[1].eq_ignore_ascii_case(&b'x')
    {
        return true;
    }
    // Reject 2-label versioned filenames with colliding ccTLDs such as `draft@v2.md` or `main@v2.rs`.
    if first.len() >= 2
        && first.as_bytes()[0].eq_ignore_ascii_case(&b'v')
        && first[1..].bytes().all(|b| b.is_ascii_digit())
        && VERSIONED_FILE_COLLIDING_TLDS.binary_search(&tld).is_ok()
    {
        return true;
    }
    false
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
        || local.starts_with(['-', '+'])
        || domain.contains('@')
        || local.len() > 64
        || domain.len() > 253
        || !domain.contains('.')
    {
        return None;
    }
    if !local.split('.').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+'))
    }) {
        return None;
    }
    if !is_valid_ascii_domain(domain) {
        return None;
    }
    if !has_mailto && is_non_email_bare_domain(domain) {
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
    fn rejects_bare_domains_and_non_ascii_www_hosts() {
        for rejected in [
            "4.现有解析器的高频边界补全",
            "1.简介",
            "一.概述",
            "3.1.核心方案",
            "4.第一句。第二句",
            "foo。bar.com",
            "项目.cn",
            "1.🎉",
            "🎉.com",
            "www.1.中文",
            "www.foo。com",
            "www.foo.xn--fiqs8s",
            "https://foo。bar.com",
            "github.com",
            "github.com/aihaipeng/nami",
            "claude.ai/chat",
            "MacBook.Pro",
            "logo.ai",
            "config.dev",
            "user.online",
        ] {
            assert_eq!(classify_text_subtype(rejected), None, "{rejected}");
        }
        assert_eq!(classify_text_subtype("www.example.com/docs"), Some("link"));
        assert_eq!(
            classify_text_subtype("https://例子.测试/路径"),
            Some("link")
        );
    }

    #[test]
    fn long_padding_keeps_unicode_boundaries_and_the_original_subtype() {
        let spaces = " ".repeat(128 * 1024);
        for core in [
            "https://example.org/中文",
            "name@example.org",
            "#aabbcc",
            "正文",
            "",
        ] {
            let raw = format!("{spaces}\u{feff}\u{3000}{spaces}{core}{spaces}\u{200b}\t{spaces}");
            assert_eq!(trim_classify_noise(&raw), core);
            assert_eq!(classify_text_subtype(&raw), classify_text_subtype(core));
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
            "/Users/apple/icon@2x.png",
            "~/Desktop/logo@3x.png",
            "/tmp/contact@gmail.com",
        ] {
            assert_eq!(classify_text_subtype(path), None, "{path}");
        }
    }

    #[test]
    fn non_email_tld_tables_are_strictly_sorted_lowercase_ascii() {
        for table in [NON_EMAIL_TLDS, VERSIONED_FILE_COLLIDING_TLDS] {
            assert!(!table.is_empty());
            for entry in table {
                assert!(!entry.is_empty());
                assert!(
                    entry
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
                    "invalid non-email TLD entry: {entry:?}"
                );
            }
            assert!(
                table.windows(2).all(|w| w[0] < w[1]),
                "non-email TLD table must be strictly sorted"
            );
        }
    }

    #[test]
    fn rejects_email_false_positives_and_paths_while_accepting_real_emails() {
        for valid in [
            "user@example.com",
            "name_01@163.com",
            "a-b@vip.126.com",
            "a+b@example.test",
            "support@openai.ai",
            "hi@linear.app",
            "team@notion.so",
            "hello@proton.me",
            "contact@company.studio",
            "user@wp.pl",
            "ops@fly.sh",
            "admin@example.rs",
            "info@clinic.md",
            "mailto:team@example.test",
            "mailto:admin@server.local",
            "user@xn--fsqu00a.xn--0zwm56d",
        ] {
            assert_eq!(classify_text_subtype(valid), Some("email"), "{valid}");
        }
        for rejected in [
            "icon@2x.png",
            "logo@3x.webp",
            "draft@v2.md",
            "main@v2.rs",
            "script@v1.sh",
            "pkg@v2.py",
            "lib@v2.so",
            "logo@2x.ai",
            "sprite@4x.io",
            "root@server.local",
            "admin@db.internal",
            "#channel@workspace.slack",
            "a+b?c%0a@example.test",
            "foo/bar@example.com",
            "/Users/apple/icon@2x.png",
            "~/Desktop/logo@3x.png",
            "user@foo.xn--99999",
        ] {
            assert_eq!(classify_text_subtype(rejected), None, "{rejected}");
        }
    }
}
