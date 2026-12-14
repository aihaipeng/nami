use super::{
    http::{
        get_following_safe_redirects, read_bounded_bytes, FetchErrorKind, FetchPolicy,
        RedirectOptions, SafeHttpClient,
    },
    DETAIL_HTML_TOTAL_TIMEOUT, FALLBACK_ICON_COVER_MIN_DIM, INITIAL_BODY_CAP,
    INTERSTITIAL_TITLE_MARKERS, MAX_FALLBACK_ICON_CANDIDATES, MAX_HTML_BYTES, MAX_OEMBED_BYTES,
    MAX_PRIMARY_COVER_CANDIDATES, MAX_TITLE_CHARS, OEMBED_TOTAL_TIMEOUT,
    SOCIAL_FALLBACK_USER_AGENT, TWITTER_FALLBACK_USER_AGENT,
};
use encoding_rs::Encoding;
use reqwest::{header, Url};
use serde::Deserialize;
use std::borrow::Cow;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ParsedHeadMetadata {
    pub(super) title: Option<String>,
    pub(super) image_urls: Vec<String>,
    pub(super) fallback_icon_urls: Vec<String>,
    pub(super) favicon_urls: Vec<String>,
    pub(super) has_structured_og: bool,
}

#[derive(Debug, Deserialize)]
struct OEmbedPayload {
    title: Option<String>,
    thumbnail_url: Option<String>,
}

fn extract_charset_from_content_type(content_type: &str) -> Option<&'static Encoding> {
    for part in content_type.split(';').skip(1) {
        let trimmed = part.trim();
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("charset") {
            let label = val.trim().trim_matches(|ch| ch == '"' || ch == '\'');
            if let Some(enc) = Encoding::for_label(label.as_bytes()) {
                return Some(enc);
            }
        }
    }
    None
}

fn sniff_meta_charset(prefix: &[u8]) -> Option<&'static Encoding> {
    let limit = prefix.len().min(2048);
    let sample = String::from_utf8_lossy(&prefix[..limit]);
    let bytes = sample.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        let Some(rel_lt) = bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        let tag_start = i + rel_lt + 1;
        if tag_start + 4 > len {
            break;
        }
        if !bytes[tag_start..tag_start + 4].eq_ignore_ascii_case(b"meta")
            || (tag_start + 4 < len
                && !bytes[tag_start + 4].is_ascii_whitespace()
                && bytes[tag_start + 4] != b'/')
        {
            i = tag_start;
            continue;
        }
        let Some(tag_end) = find_tag_end(&sample, tag_start + 4) else {
            break;
        };
        let attrs = parse_tag_attributes(&sample[tag_start + 4..tag_end]);
        i = tag_end + 1;

        let mut is_http_equiv_ct = false;
        let mut content_attr: Option<String> = None;
        for (name, val) in attrs {
            match name.as_str() {
                "charset" => {
                    if let Some(enc) = Encoding::for_label(val.trim().as_bytes()) {
                        return Some(enc);
                    }
                }
                "http-equiv" if val.trim().eq_ignore_ascii_case("content-type") => {
                    is_http_equiv_ct = true;
                }
                "content" if content_attr.is_none() => {
                    content_attr = Some(val);
                }
                _ => {}
            }
        }
        if is_http_equiv_ct {
            if let Some(content) = content_attr {
                if let Some(enc) = extract_charset_from_content_type(&content) {
                    return Some(enc);
                }
            }
        }
    }
    None
}

fn decode_html_bytes<'a>(
    bytes: &'a [u8],
    header_encoding: Option<&'static Encoding>,
) -> Cow<'a, str> {
    if let Some((enc, bom_len)) = Encoding::for_bom(bytes) {
        let (decoded, _) = enc.decode_without_bom_handling(&bytes[bom_len..]);
        return decoded;
    }
    let encoding = header_encoding
        .or_else(|| sniff_meta_charset(bytes))
        .unwrap_or(encoding_rs::UTF_8);
    let (decoded, _) = encoding.decode_without_bom_handling(bytes);
    decoded
}

pub(super) async fn read_and_parse_html_head(
    mut response: reqwest::Response,
    resolved_url: &Url,
    max_bytes: usize,
) -> Result<ParsedHeadMetadata, FetchErrorKind> {
    let raw_content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let lower_ct = raw_content_type.to_ascii_lowercase();
    if !lower_ct.is_empty()
        && !lower_ct.contains("text/html")
        && !lower_ct.contains("application/xhtml+xml")
    {
        return Err(FetchErrorKind::Structural("non_html"));
    }
    let header_encoding = extract_charset_from_content_type(&raw_content_type);

    let mut buffer = Vec::with_capacity(INITIAL_BODY_CAP.min(max_bytes));
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| FetchErrorKind::Transient("read_error"))?
    {
        let remaining = max_bytes.saturating_sub(buffer.len());
        if remaining == 0 {
            break;
        }
        let prev_len = buffer.len();
        let take = chunk.len().min(remaining);
        buffer.extend_from_slice(&chunk[..take]);
        // Incremental O(N) scan with 6-byte overlap (`b"</head>".len() - 1`).
        let scan_from = prev_len.saturating_sub(6);
        if contains_ascii_case_insensitive(&buffer[scan_from..], b"</head>")
            || buffer.len() >= max_bytes
        {
            break;
        }
    }

    // Valid UTF-8 borrows directly from `buffer` with zero extra allocation.
    let html = decode_html_bytes(&buffer, header_encoding);
    Ok(parse_html_head(&html, resolved_url))
}

fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str, start: usize) -> Option<usize> {
    let hay = haystack.as_bytes();
    let ned = needle.as_bytes();
    if ned.is_empty() || start >= hay.len() || hay.len() - start < ned.len() {
        return None;
    }
    for offset in start..=(hay.len() - ned.len()) {
        if hay[offset..offset + ned.len()].eq_ignore_ascii_case(ned) {
            return Some(offset);
        }
    }
    None
}

fn parse_tag_attributes(raw: &str) -> Vec<(String, String)> {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut attrs = Vec::new();
    let mut i = 0;

    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= len {
            break;
        }
        let name_start = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = raw[name_start..i].to_ascii_lowercase();
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            attrs.push((name, String::new()));
            continue;
        }
        i += 1; // skip '='
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            attrs.push((name, String::new()));
            break;
        }
        let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let val_start = i;
            while i < len && bytes[i] != quote {
                i += 1;
            }
            let slice = &raw[val_start..i];
            if i < len {
                i += 1;
            }
            slice
        } else {
            let val_start = i;
            while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            &raw[val_start..i]
        };
        attrs.push((
            name,
            html_escape::decode_html_entities(value.trim()).into_owned(),
        ));
    }
    attrs
}

fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(q) = quote {
            if byte == q {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn clean_title(raw: &str) -> Option<String> {
    let decoded = html_escape::decode_html_entities(raw);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bounded: String = trimmed.chars().take(MAX_TITLE_CHARS).collect();
    Some(bounded)
}

fn is_disallowed_preview_image_href(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.starts_with("data:")
        || lower.ends_with(".svg")
        || lower.contains(".svg?")
        || lower.contains(".svg#")
}

fn href_path_has_ext(lower_href: &str, ext: &str) -> bool {
    lower_href
        .split(['?', '#'])
        .next()
        .is_some_and(|path| path.ends_with(ext))
}

fn is_disallowed_fallback_icon_href(raw: &str, mime: Option<&str>) -> bool {
    let lower_href = raw.trim().to_ascii_lowercase();
    let lower_mime = mime.unwrap_or("").to_ascii_lowercase();
    is_disallowed_preview_image_href(&lower_href)
        || lower_mime.contains("svg")
        || lower_mime.contains("x-icon")
        || lower_mime.contains("vnd.microsoft.icon")
        || href_path_has_ext(&lower_href, ".ico")
}

fn parse_icon_size_pairs(sizes: &str) -> impl Iterator<Item = (u32, u32)> + '_ {
    sizes.split_whitespace().filter_map(|token| {
        let (w, h) = token.split_once(['x', 'X'])?;
        let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
        (w > 0 && h > 0).then_some((w, h))
    })
}

fn parse_icon_size(sizes: &str) -> Option<u32> {
    parse_icon_size_pairs(sizes)
        .map(|(w, h)| w.max(h))
        .min_by_key(|dim| dim.abs_diff(64))
}

fn parse_max_icon_min_axis(sizes: &str) -> Option<u32> {
    parse_icon_size_pairs(sizes).map(|(w, h)| w.min(h)).max()
}

fn score_fallback_icon_candidate(
    rel: &str,
    href: &str,
    sizes: Option<&str>,
    mime: Option<&str>,
) -> i32 {
    if is_disallowed_fallback_icon_href(href, mime) {
        return -10_000;
    }
    let tokens: Vec<&str> = rel.split_whitespace().collect();
    if tokens.contains(&"mask-icon") {
        return -10_000;
    }
    let declared_min_axis = sizes.and_then(parse_max_icon_min_axis);
    if declared_min_axis.is_some_and(|dim| dim < FALLBACK_ICON_COVER_MIN_DIM) {
        return -10_000;
    }
    let is_touch_or_fluid = tokens.contains(&"apple-touch-icon")
        || tokens.contains(&"apple-touch-icon-precomposed")
        || tokens.contains(&"fluid-icon");
    let mut score = if is_touch_or_fluid {
        declared_min_axis.map_or(260, |dim| 300 + dim.min(512) as i32)
    } else if tokens.contains(&"icon") {
        let Some(dim) = declared_min_axis else {
            return -10_000;
        };
        200 + dim.min(512) as i32
    } else {
        return -10_000;
    };

    let lower_href = href.trim().to_ascii_lowercase();
    let lower_mime = mime.unwrap_or("").to_ascii_lowercase();
    if lower_mime.contains("png")
        || lower_mime.contains("webp")
        || href_path_has_ext(&lower_href, ".png")
        || href_path_has_ext(&lower_href, ".webp")
    {
        score += 20;
    }
    score
}

fn score_favicon_candidate(rel: &str, href: &str, sizes: Option<&str>, mime: Option<&str>) -> i32 {
    let lower_href = href.to_ascii_lowercase();
    let lower_mime = mime.unwrap_or("").to_ascii_lowercase();
    // macOS ImageIO only decodes raster formats, and SVG favicons are skipped for safety.
    if lower_mime.contains("svg")
        || lower_href.ends_with(".svg")
        || lower_href.contains(".svg?")
        || lower_href.starts_with("data:")
    {
        return -10_000;
    }
    let tokens: Vec<&str> = rel.split_whitespace().collect();
    if tokens.contains(&"mask-icon") {
        return -10_000;
    }
    let mut score = if tokens.contains(&"icon") && !tokens.contains(&"apple-touch-icon") {
        if tokens.contains(&"shortcut") {
            180
        } else {
            220
        }
    } else if tokens.contains(&"apple-touch-icon")
        || tokens.contains(&"apple-touch-icon-precomposed")
    {
        160
    } else {
        return -10_000;
    };

    if lower_mime.contains("png") || lower_href.ends_with(".png") || lower_href.contains(".png?") {
        score += 30;
    }
    if let Some(dim) = sizes.and_then(parse_icon_size) {
        let diff = dim.abs_diff(64).min(200) as i32;
        score += 100 - (diff / 2);
    }
    score
}

fn resolve_http_url(base: &Url, raw: &str) -> Option<String> {
    let mut resolved = base.join(raw.trim()).ok()?;
    if !matches!(resolved.scheme(), "http" | "https") {
        return None;
    }
    resolved.set_fragment(None);
    Some(resolved.into())
}

fn collect_unique_http_urls(
    base: &Url,
    raws: impl IntoIterator<Item = String>,
    limit: usize,
) -> Vec<String> {
    let mut out = Vec::with_capacity(limit);
    for raw in raws {
        if let Some(url) = resolve_http_url(base, &raw) {
            if !out.contains(&url) {
                out.push(url);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

#[derive(Default)]
struct HeadParseAcc {
    og_title: Option<String>,
    twitter_title: Option<String>,
    doc_title: Option<String>,
    og_images_raw: Vec<String>,
    twitter_images_raw: Vec<String>,
    scored_fallback_icons_raw: Vec<(i32, String)>,
    scored_favicons_raw: Vec<(i32, String)>,
}

fn apply_meta_tag(acc: &mut HeadParseAcc, attr_str: &str) {
    let attrs = parse_tag_attributes(attr_str);
    let mut keys: Vec<String> = Vec::with_capacity(2);
    let mut itemprop_image = false;
    let mut content: Option<String> = None;
    for (attr_name, attr_val) in attrs {
        match attr_name.as_str() {
            "property" | "name" => {
                let lower = attr_val.to_ascii_lowercase();
                if !lower.is_empty() && !keys.contains(&lower) {
                    keys.push(lower);
                }
            }
            "itemprop" if attr_val.eq_ignore_ascii_case("image") => {
                itemprop_image = true;
            }
            "content" if content.is_none() && !attr_val.is_empty() => {
                content = Some(attr_val);
            }
            _ => {}
        }
    }
    let Some(content) = content else {
        return;
    };
    if itemprop_image && !is_disallowed_fallback_icon_href(&content, None) {
        acc.scored_fallback_icons_raw
            .push((900, content.trim().to_string()));
    }
    for key in keys {
        match key.as_str() {
            "og:title" if acc.og_title.is_none() => {
                acc.og_title = clean_title(&content);
            }
            "twitter:title" if acc.twitter_title.is_none() => {
                acc.twitter_title = clean_title(&content);
            }
            "og:image:secure_url" | "og:image" | "og:image:url"
                if !is_disallowed_preview_image_href(&content) && acc.og_images_raw.len() < 4 =>
            {
                let trimmed = content.trim().to_string();
                if !acc.og_images_raw.contains(&trimmed) {
                    acc.og_images_raw.push(trimmed);
                }
            }
            "twitter:image" | "twitter:image:src"
                if !is_disallowed_preview_image_href(&content)
                    && acc.twitter_images_raw.len() < 3 =>
            {
                let trimmed = content.trim().to_string();
                if !acc.twitter_images_raw.contains(&trimmed) {
                    acc.twitter_images_raw.push(trimmed);
                }
            }
            "msapplication-tileimage" if !is_disallowed_fallback_icon_href(&content, None) => {
                acc.scored_fallback_icons_raw
                    .push((180, content.trim().to_string()));
            }
            _ => {}
        }
    }
}

fn apply_link_tag(acc: &mut HeadParseAcc, attr_str: &str) {
    let attrs = parse_tag_attributes(attr_str);
    let mut rel: Option<String> = None;
    let mut href: Option<String> = None;
    let mut sizes: Option<String> = None;
    let mut mime: Option<String> = None;
    for (attr_name, attr_val) in attrs {
        match attr_name.as_str() {
            "rel" => rel = Some(attr_val.to_ascii_lowercase()),
            "href" => href = Some(attr_val),
            "sizes" => sizes = Some(attr_val),
            "type" => mime = Some(attr_val),
            _ => {}
        }
    }
    if let (Some(rel), Some(href)) = (rel, href) {
        let score = score_favicon_candidate(&rel, &href, sizes.as_deref(), mime.as_deref());
        if score > 0 {
            acc.scored_favicons_raw
                .push((score, href.trim().to_string()));
        }
        let fallback_score =
            score_fallback_icon_candidate(&rel, &href, sizes.as_deref(), mime.as_deref());
        if fallback_score > 0 {
            acc.scored_fallback_icons_raw
                .push((fallback_score, href.trim().to_string()));
        }
    }
}

pub(super) fn parse_html_head(html: &str, resolved_url: &Url) -> ParsedHeadMetadata {
    let slice = if let Some(end) = find_ascii_case_insensitive(html, "</head>", 0) {
        &html[..end]
    } else {
        html
    };

    let bytes = slice.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let mut effective_base: Option<Url> = None;
    let mut acc = HeadParseAcc::default();

    while i < len {
        let Some(rel_lt) = bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        let tag_start = i + rel_lt;
        if slice[tag_start..].starts_with("<!--") {
            if let Some(end) = slice[tag_start + 4..].find("-->") {
                i = tag_start + 4 + end + 3;
            } else {
                break;
            }
            continue;
        }
        let name_start = tag_start + 1;
        if name_start >= len {
            break;
        }
        if bytes[name_start] == b'/' || bytes[name_start] == b'!' || bytes[name_start] == b'?' {
            if let Some(end) = find_tag_end(slice, name_start) {
                i = end + 1;
            } else {
                break;
            }
            continue;
        }
        let mut name_end = name_start;
        while name_end < len
            && !bytes[name_end].is_ascii_whitespace()
            && bytes[name_end] != b'>'
            && bytes[name_end] != b'/'
        {
            name_end += 1;
        }
        let tag_name = slice[name_start..name_end].to_ascii_lowercase();
        let Some(tag_end) = find_tag_end(slice, name_end) else {
            break;
        };
        let attr_str = &slice[name_end..tag_end];
        i = tag_end + 1;

        match tag_name.as_str() {
            "script" | "style" | "noscript" => {
                let closer = match tag_name.as_str() {
                    "script" => "</script>",
                    "style" => "</style>",
                    _ => "</noscript>",
                };
                if let Some(close_pos) = find_ascii_case_insensitive(slice, closer, i) {
                    i = close_pos + closer.len();
                } else {
                    break;
                }
            }
            "base" => {
                if effective_base.is_none() {
                    for (attr_name, attr_val) in parse_tag_attributes(attr_str) {
                        if attr_name == "href" && !attr_val.trim().is_empty() {
                            if let Ok(joined) = resolved_url.join(attr_val.trim()) {
                                if matches!(joined.scheme(), "http" | "https") {
                                    effective_base = Some(joined);
                                }
                            }
                            break;
                        }
                    }
                }
            }
            "title" => {
                if let Some(close_pos) = find_ascii_case_insensitive(slice, "</title>", i) {
                    if acc.doc_title.is_none() {
                        acc.doc_title = clean_title(&slice[i..close_pos]);
                    }
                    i = close_pos + "</title>".len();
                }
            }
            "meta" => apply_meta_tag(&mut acc, attr_str),
            "link" => apply_link_tag(&mut acc, attr_str),
            _ => {}
        }
    }

    let base_url = effective_base.as_ref().unwrap_or(resolved_url);
    let image_urls = collect_unique_http_urls(
        base_url,
        acc.og_images_raw.into_iter().chain(acc.twitter_images_raw),
        MAX_PRIMARY_COVER_CANDIDATES,
    );
    acc.scored_fallback_icons_raw
        .sort_by_key(|a| std::cmp::Reverse(a.0));
    let fallback_icon_urls = collect_unique_http_urls(
        base_url,
        acc.scored_fallback_icons_raw
            .into_iter()
            .map(|(_, raw)| raw),
        MAX_FALLBACK_ICON_CANDIDATES + image_urls.len(),
    )
    .into_iter()
    .filter(|url| !image_urls.contains(url))
    .take(MAX_FALLBACK_ICON_CANDIDATES)
    .collect();
    acc.scored_favicons_raw
        .sort_by_key(|a| std::cmp::Reverse(a.0));
    let favicon_urls = collect_unique_http_urls(
        base_url,
        acc.scored_favicons_raw.into_iter().map(|(_, raw)| raw),
        3,
    );

    let has_structured_og =
        acc.og_title.is_some() || acc.twitter_title.is_some() || !image_urls.is_empty();

    ParsedHeadMetadata {
        title: acc.og_title.or(acc.twitter_title).or(acc.doc_title),
        image_urls,
        fallback_icon_urls,
        favicon_urls,
        has_structured_og,
    }
}

pub(super) fn is_bot_interstitial(parsed: &ParsedHeadMetadata) -> bool {
    if parsed.has_structured_og {
        return false;
    }
    let Some(title) = parsed.title.as_deref() else {
        return false;
    };
    let lower = title.trim().to_ascii_lowercase();
    INTERSTITIAL_TITLE_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

fn is_twitter_host(lower_host: &str) -> bool {
    matches!(
        lower_host,
        "x.com" | "www.x.com" | "twitter.com" | "www.twitter.com" | "mobile.twitter.com"
    )
}

fn is_social_shell_host(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    is_twitter_host(&lower)
        || matches!(
            lower.as_str(),
            "instagram.com"
                | "www.instagram.com"
                | "facebook.com"
                | "www.facebook.com"
                | "m.facebook.com"
                | "threads.net"
                | "www.threads.net"
                | "linkedin.com"
                | "www.linkedin.com"
        )
}

fn fallback_social_ua(url: &Url) -> &'static str {
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if is_twitter_host(&host) {
        TWITTER_FALLBACK_USER_AGENT
    } else {
        SOCIAL_FALLBACK_USER_AGENT
    }
}

fn resolve_oembed_endpoint(url: &Url, policy: &FetchPolicy) -> Option<Url> {
    #[cfg(test)]
    if let Some(ref endpoint) = policy.oembed_override {
        return Url::parse(endpoint).ok();
    }
    #[cfg(not(test))]
    let _ = policy;

    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    let path = url.path();
    let base = match host.as_str() {
        "youtube.com" | "www.youtube.com" | "m.youtube.com"
            if path == "/watch" || path.starts_with("/shorts/") =>
        {
            "https://www.youtube.com/oembed"
        }
        "youtu.be" if path.len() > 1 => "https://www.youtube.com/oembed",
        "vimeo.com" | "www.vimeo.com"
            if path.len() > 1 && path[1..].bytes().all(|b| b.is_ascii_digit()) =>
        {
            "https://vimeo.com/api/oembed.json"
        }
        "open.spotify.com" if path.len() > 1 => "https://open.spotify.com/oembed",
        "figma.com" | "www.figma.com"
            if path.starts_with("/file/")
                || path.starts_with("/design/")
                || path.starts_with("/board/") =>
        {
            "https://www.figma.com/api/oembed"
        }
        "reddit.com" | "www.reddit.com" | "old.reddit.com"
            if path.starts_with("/r/") && path.contains("/comments/") =>
        {
            "https://www.reddit.com/oembed"
        }
        _ => return None,
    };

    let mut endpoint = Url::parse(base).ok()?;
    endpoint
        .query_pairs_mut()
        .append_pair("url", url.as_str())
        .append_pair("format", "json");
    Some(endpoint)
}

async fn fetch_oembed_metadata(
    client: &SafeHttpClient,
    endpoint: Url,
    policy: &FetchPolicy,
) -> Option<(Option<String>, Option<String>)> {
    let opts = RedirectOptions::json(OEMBED_TOTAL_TIMEOUT);
    let (resolved, response) = get_following_safe_redirects(client, endpoint, &opts, policy)
        .await
        .ok()?;
    let bytes = read_bounded_bytes(response, MAX_OEMBED_BYTES).await.ok()?;
    let payload: OEmbedPayload = serde_json::from_slice(&bytes).ok()?;
    let title = payload.title.as_deref().and_then(clean_title);
    let image = payload
        .thumbnail_url
        .filter(|raw| !is_disallowed_preview_image_href(raw))
        .and_then(|raw| resolve_http_url(&resolved, &raw));
    if title.is_none() && image.is_none() {
        None
    } else {
        Some((title, image))
    }
}

/// Conditional single fallback (at most 1 extra request, never for Blocked/Structural errors):
/// 1. Official JSON oEmbed whitelist when title or cover image is missing.
/// 2. Social-preview UA retry when hitting 403, interstitial bot wall, or known JS-shell host.
pub(super) async fn extract_social_fallback_oembed(
    client: &SafeHttpClient,
    origin_url: &Url,
    resolved_url: &mut Url,
    parsed: &mut ParsedHeadMetadata,
    primary_err: &mut Option<FetchErrorKind>,
    interstitial: &mut bool,
    policy: &FetchPolicy,
) {
    let mut used_fallback = false;
    if let Some(oembed_endpoint) = resolve_oembed_endpoint(resolved_url, policy) {
        if primary_err.is_some() || parsed.title.is_none() || parsed.image_urls.is_empty() {
            used_fallback = true;
            if let Some((oe_title, oe_image)) =
                fetch_oembed_metadata(client, oembed_endpoint, policy).await
            {
                if parsed.title.is_none() {
                    parsed.title = oe_title;
                }
                if let Some(img) = oe_image {
                    if !parsed.image_urls.contains(&img) {
                        parsed.image_urls.insert(0, img);
                        parsed.image_urls.truncate(MAX_PRIMARY_COVER_CANDIDATES);
                    }
                }
                *primary_err = None;
                *interstitial = false;
            }
        }
    }

    let should_try_social_ua = !used_fallback
        && (*interstitial
            || matches!(
                primary_err,
                Some(FetchErrorKind::Transient("http_status_403"))
            )
            || (primary_err.is_none()
                && !parsed.has_structured_og
                && is_social_shell_host(resolved_url)));

    if should_try_social_ua {
        let fb_opts =
            RedirectOptions::html(DETAIL_HTML_TOTAL_TIMEOUT, fallback_social_ua(resolved_url));
        if let Ok((fb_resolved, fb_resp)) =
            get_following_safe_redirects(client, origin_url.clone(), &fb_opts, policy).await
        {
            if let Ok(fb_head) =
                read_and_parse_html_head(fb_resp, &fb_resolved, MAX_HTML_BYTES).await
            {
                if !is_bot_interstitial(&fb_head)
                    && (fb_head.title.is_some() || !fb_head.image_urls.is_empty())
                {
                    *resolved_url = fb_resolved;
                    *parsed = fb_head;
                    *primary_err = None;
                    *interstitial = false;
                }
            }
        }
    }
}
