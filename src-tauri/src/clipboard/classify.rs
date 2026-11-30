use reqwest::Url;

pub const TEXT_SUBTYPE_LINK: &str = "link";
pub const TEXT_SUBTYPE_EMAIL: &str = "email";
pub const TEXT_SUBTYPE_COLOR: &str = "color";

const MAX_LINK_OR_EMAIL_UTF16: usize = 4096;

/// Classifies a `kind = "text"` clipboard payload into its mutually exclusive
/// content subtype (`"color"`, `"link"`, or `"email"`), or `None` for ordinary text.
///
/// Rules mirror `src/clipboard/contentRecognition.ts` so backend SQL filtering
/// and frontend L1/detail presentation stay in exact agreement.
pub fn classify_text_subtype(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_color(trimmed) {
        return Some(TEXT_SUBTYPE_COLOR);
    }
    classify_link_or_email(trimmed)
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

fn classify_link_or_email(value: &str) -> Option<&'static str> {
    if value.is_empty()
        || value.len() > MAX_LINK_OR_EMAIL_UTF16 * 4
        || value.encode_utf16().count() > MAX_LINK_OR_EMAIL_UTF16
        || value.contains('\\')
        || value.chars().any(|ch| {
            ch.is_control() || ch.is_whitespace() || matches!(ch, '\u{2028}' | '\u{2029}')
        })
    {
        return None;
    }

    let has_scheme = starts_with_ignore_ascii_case(value, "http://")
        || starts_with_ignore_ascii_case(value, "https://");
    let has_www = !has_scheme && starts_with_ignore_ascii_case(value, "www.");
    if has_scheme || has_www {
        if has_scheme {
            let after_scheme = value.split_once("://").map_or("", |(_, rest)| rest);
            if after_scheme.starts_with('/') {
                return None;
            }
        }
        let prefixed;
        let candidate = if has_www {
            prefixed = format!("https://{value}");
            prefixed.as_str()
        } else {
            value
        };
        let url = Url::parse(candidate).ok()?;
        if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        if has_www
            && !url
                .host_str()
                .and_then(|host| host.strip_prefix("www."))
                .is_some_and(|rest| rest.contains('.'))
        {
            return None;
        }
        return Some(TEXT_SUBTYPE_LINK);
    }

    let (local, domain) = value.split_once('@')?;
    if local.is_empty()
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
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&byte))
    }) {
        return None;
    }
    if !domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }) {
        return None;
    }
    Some(TEXT_SUBTYPE_EMAIL)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn classifies_links_and_emails_consistently() {
        for link in [
            "https://example.com",
            "  http://example.com/path?a=1#hash  ",
            "HTTPS://Sub.Example.Test:8080/a",
            "www.example.com/docs",
        ] {
            assert_eq!(classify_text_subtype(link), Some("link"), "{link}");
        }
        for email in [
            "user@example.com",
            "  first.last+tag@sub.example.co.uk ",
            "a+b?c%0a@example.test",
        ] {
            assert_eq!(classify_text_subtype(email), Some("email"), "{email}");
        }
        for plain in [
            "",
            "   ",
            "hello world",
            "example.com",
            "www.localhost",
            "www.",
            "https:///example.com",
            "https://user:pass@example.com",
            "see https://example.com",
            "https://example.com\nsecond line",
            "file:///tmp/test.txt",
            "javascript:alert(1)",
            "mailto:user@example.com",
            "user@localhost",
            "a..b@example.com",
            "a@example.com,b@example.com",
            "a@example.com?subject=hi",
            "/Users/apple/Work/Nami",
        ] {
            assert_eq!(classify_text_subtype(plain), None, "{plain}");
        }
    }
}
