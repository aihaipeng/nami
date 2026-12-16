use super::{
    http::{
        get_following_safe_redirects, has_sensitive_query_params, prepare_image_url,
        read_bounded_bytes, strip_tracking_query_params, validate_url_host, FetchErrorKind,
        FetchPolicy, RedirectOptions, SafeHttpClient,
    },
    DETAIL_HTML_TOTAL_TIMEOUT, FALLBACK_ICON_COVER_MIN_DIM, INITIAL_BODY_CAP,
    INTERSTITIAL_TITLE_MARKERS, MAX_FALLBACK_ICON_CANDIDATES, MAX_HTML_BYTES, MAX_OEMBED_BYTES,
    MAX_PRIMARY_COVER_CANDIDATES, MAX_TITLE_CHARS, OEMBED_TOTAL_TIMEOUT,
    SOCIAL_FALLBACK_USER_AGENT, TWITTER_FALLBACK_USER_AGENT,
};
use encoding_rs::Encoding;
use reqwest::{header, Url};
use serde::Deserialize;
use std::{borrow::Cow, io};

const MAX_FAVICON_CANDIDATES: usize = 3;
const MAX_RANKED_FALLBACK_ICONS: usize =
    MAX_FALLBACK_ICON_CANDIDATES + MAX_PRIMARY_COVER_CANDIDATES;
const MAX_CANDIDATE_URL_BYTES: usize = 8 * 1024;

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
        let mut content_attr = None;
        for (name, val) in attrs {
            if name.eq_ignore_ascii_case("charset") {
                let label = html_escape::decode_html_entities(val);
                if let Some(enc) = Encoding::for_label(label.trim().as_bytes()) {
                    return Some(enc);
                }
            } else if name.eq_ignore_ascii_case("http-equiv") {
                is_http_equiv_ct |= html_escape::decode_html_entities(val)
                    .trim()
                    .eq_ignore_ascii_case("content-type");
            } else if name.eq_ignore_ascii_case("content") && content_attr.is_none() {
                content_attr = Some(html_escape::decode_html_entities(val));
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
        .unwrap_or("");
    let lower_ct = raw_content_type.to_ascii_lowercase();
    if !lower_ct.is_empty()
        && !lower_ct.contains("text/html")
        && !lower_ct.contains("application/xhtml+xml")
    {
        return Err(FetchErrorKind::Structural("non_html"));
    }
    let header_encoding = extract_charset_from_content_type(raw_content_type);

    let mut buffer = Vec::with_capacity(INITIAL_BODY_CAP.min(max_bytes));
    'body: while buffer.len() < max_bytes {
        let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| FetchErrorKind::Transient("read_error"))?
        else {
            break;
        };
        let take = chunk.len().min(max_bytes - buffer.len());
        for part in chunk[..take].chunks(INITIAL_BODY_CAP) {
            let scan_from = buffer.len().saturating_sub(b"</head>".len() - 1);
            buffer.extend_from_slice(part);
            if let Some(end) = buffer[scan_from..]
                .windows(b"</head>".len())
                .position(|window| window.eq_ignore_ascii_case(b"</head>"))
            {
                buffer.truncate(scan_from + end);
                break 'body;
            }
        }
    }
    drop(response);

    Ok(match decode_html_bytes(&buffer, header_encoding) {
        Cow::Borrowed(html) => parse_html_head(html, resolved_url),
        Cow::Owned(html) => {
            drop(buffer);
            parse_html_head(&html, resolved_url)
        }
    })
}

fn find_tag_start(html: &str, tag: &str, start: usize) -> Option<usize> {
    let name = tag.strip_prefix('<')?.as_bytes();
    html.get(start..)?
        .match_indices('<')
        .map(|(offset, _)| start + offset)
        .find(|&offset| {
            html.as_bytes()
                .get(offset + 1..offset + 1 + name.len())
                .is_some_and(|bytes| bytes.eq_ignore_ascii_case(name))
        })
}

fn parse_tag_attributes(raw: &str) -> impl Iterator<Item = (&str, &str)> {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    std::iter::from_fn(move || {
        while i < len {
            while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
                i += 1;
            }
            let name_start = i;
            while i < len
                && !bytes[i].is_ascii_whitespace()
                && !matches!(bytes[i], b'=' | b'/' | b'>')
            {
                i += 1;
            }
            if i == name_start {
                i += 1;
                continue;
            }
            let name = &raw[name_start..i];
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i == len || bytes[i] != b'=' {
                return Some((name, ""));
            }
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i == len {
                return Some((name, ""));
            }
            let value = if matches!(bytes[i], b'"' | b'\'') {
                let quote = bytes[i];
                i += 1;
                let start = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                let value = &raw[start..i];
                if i < len {
                    i += 1;
                }
                value
            } else {
                let start = i;
                while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                &raw[start..i]
            };
            return Some((name, value.trim()));
        }
        None
    })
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

#[derive(Default)]
struct TitleWriter {
    text: String,
    chars: usize,
    space_pending: bool,
}

impl io::Write for TitleWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
        for ch in text.chars() {
            if self.chars == MAX_TITLE_CHARS {
                return Err(io::ErrorKind::WriteZero.into());
            }
            if ch.is_whitespace() {
                self.space_pending = self.chars != 0;
                continue;
            }
            if self.space_pending {
                self.text.push(' ');
                self.chars += 1;
                self.space_pending = false;
                if self.chars == MAX_TITLE_CHARS {
                    return Err(io::ErrorKind::WriteZero.into());
                }
            }
            self.text.push(ch);
            self.chars += 1;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn clean_title(raw: &str) -> Option<String> {
    let mut title = TitleWriter::default();
    // Once the display limit is reached, decoding the rest of the title is unnecessary.
    let _ = html_escape::decode_html_entities_to_writer(raw, &mut title);
    (!title.text.is_empty()).then_some(title.text)
}

fn is_disallowed_preview_image_href(raw: &str) -> bool {
    let href = raw.trim();
    href.is_empty()
        || href
            .as_bytes()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data:"))
        || href_path_has_ext(href, ".svg")
}

fn href_path_has_ext(href: &str, ext: &str) -> bool {
    let path = href.split(['?', '#']).next().unwrap_or("");
    path.as_bytes()[path.len().saturating_sub(ext.len())..].eq_ignore_ascii_case(ext.as_bytes())
}

fn is_disallowed_fallback_icon_href(raw: &str, mime: Option<&str>) -> bool {
    let lower_mime = mime.unwrap_or("");
    is_disallowed_preview_image_href(raw)
        || lower_mime.contains("svg")
        || lower_mime.contains("x-icon")
        || lower_mime.contains("vnd.microsoft.icon")
        || href_path_has_ext(raw.trim(), ".ico")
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
    let has_rel = |name| rel.split_whitespace().any(|token| token == name);
    if has_rel("mask-icon") {
        return -10_000;
    }
    let declared_min_axis = sizes.and_then(parse_max_icon_min_axis);
    if declared_min_axis.is_some_and(|dim| dim < FALLBACK_ICON_COVER_MIN_DIM) {
        return -10_000;
    }
    let is_touch_or_fluid = has_rel("apple-touch-icon")
        || has_rel("apple-touch-icon-precomposed")
        || has_rel("fluid-icon");
    let mut score = if is_touch_or_fluid {
        declared_min_axis.map_or(260, |dim| 300 + dim.min(512) as i32)
    } else if has_rel("icon") {
        let Some(dim) = declared_min_axis else {
            return -10_000;
        };
        200 + dim.min(512) as i32
    } else {
        return -10_000;
    };

    let lower_mime = mime.unwrap_or("");
    if lower_mime.contains("png")
        || lower_mime.contains("webp")
        || href_path_has_ext(href, ".png")
        || href_path_has_ext(href, ".webp")
    {
        score += 20;
    }
    score
}

fn score_favicon_candidate(rel: &str, href: &str, sizes: Option<&str>, mime: Option<&str>) -> i32 {
    let lower_mime = mime.unwrap_or("");
    // macOS ImageIO only decodes raster formats, and SVG favicons are skipped for safety.
    if lower_mime.contains("svg") || is_disallowed_preview_image_href(href) {
        return -10_000;
    }
    let has_rel = |name| rel.split_whitespace().any(|token| token == name);
    if has_rel("mask-icon") {
        return -10_000;
    }
    let mut score = if has_rel("icon") && !has_rel("apple-touch-icon") {
        if has_rel("shortcut") {
            180
        } else {
            220
        }
    } else if has_rel("apple-touch-icon") || has_rel("apple-touch-icon-precomposed") {
        160
    } else {
        return -10_000;
    };

    if lower_mime.contains("png") || href_path_has_ext(href, ".png") {
        score += 30;
    }
    if let Some(dim) = sizes.and_then(parse_icon_size) {
        let diff = dim.abs_diff(64).min(200) as i32;
        score += 100 - (diff / 2);
    }
    score
}

fn resolve_http_url(base: &Url, raw: &str, policy: &FetchPolicy) -> Option<String> {
    let raw = raw.trim();
    if raw.len() > MAX_CANDIDATE_URL_BYTES
        || raw.starts_with('#')
        || is_disallowed_preview_image_href(raw)
    {
        return None;
    }
    let mut resolved = base.join(raw).ok()?;
    if resolved.as_str().len() > MAX_CANDIDATE_URL_BYTES
        || href_path_has_ext(resolved.path(), ".svg")
    {
        return None;
    }
    prepare_image_url(&mut resolved, policy).ok()?;
    Some(resolved.into())
}

fn push_unique_url(urls: &mut Vec<String>, url: &str, limit: usize) {
    if urls.len() < limit && !urls.iter().any(|current| current == url) {
        urls.push(url.to_string());
    }
}

fn rank_icon(icons: &mut Vec<(i32, String)>, score: i32, url: &str, limit: usize) {
    if score <= 0 {
        return;
    }
    if let Some(existing) = icons.iter().position(|(_, current)| current == url) {
        if icons[existing].0 >= score {
            return;
        }
        icons.remove(existing);
    }
    let position = icons.partition_point(|(rank, _)| *rank >= score);
    if position < limit {
        if icons.len() == limit {
            icons.pop();
        }
        icons.insert(position, (score, url.to_string()));
    }
}

fn can_rank_icon(icons: &[(i32, String)], score: i32, limit: usize) -> bool {
    score > 0 && icons.get(limit - 1).is_none_or(|(last, _)| score > *last)
}

#[derive(Default)]
struct HeadParseAcc<'a> {
    og_title: Option<String>,
    twitter_title: Option<String>,
    doc_title: Option<String>,
    og_images: Vec<String>,
    twitter_images: Vec<String>,
    fallback_icons: Vec<(i32, String)>,
    favicons: Vec<(i32, String)>,
    last_link_attrs: Option<&'a str>,
    last_link_url: Option<(&'a str, Option<String>)>,
}

fn apply_meta_tag(acc: &mut HeadParseAcc<'_>, attrs: &str, base: &Url, policy: &FetchPolicy) {
    let mut og_title = false;
    let mut twitter_title = false;
    let mut og_image = false;
    let mut twitter_image = false;
    let mut fallback_score = 0;
    let mut content = None;
    for (name, value) in parse_tag_attributes(attrs) {
        if name.eq_ignore_ascii_case("content") && content.is_none() && !value.is_empty() {
            content = Some(value);
        } else if value.len() <= 128 {
            if name.eq_ignore_ascii_case("name") || name.eq_ignore_ascii_case("property") {
                match html_escape::decode_html_entities(value)
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "og:title" => og_title = true,
                    "twitter:title" => twitter_title = true,
                    "og:image:secure_url" | "og:image" | "og:image:url" => og_image = true,
                    "twitter:image" | "twitter:image:src" => twitter_image = true,
                    "msapplication-tileimage" => fallback_score = fallback_score.max(180),
                    _ => {}
                }
            } else if name.eq_ignore_ascii_case("itemprop")
                && html_escape::decode_html_entities(value).eq_ignore_ascii_case("image")
            {
                fallback_score = 900;
            }
        }
    }
    let Some(content) = content else {
        return;
    };
    if og_title && acc.og_title.is_none() {
        acc.og_title = clean_title(content);
    }
    if twitter_title && acc.twitter_title.is_none() {
        acc.twitter_title = clean_title(content);
    }
    if content.len() > MAX_CANDIDATE_URL_BYTES
        || !(fallback_score > 0
            || (og_image && acc.og_images.len() < MAX_PRIMARY_COVER_CANDIDATES)
            || (twitter_image && acc.twitter_images.len() < MAX_PRIMARY_COVER_CANDIDATES))
    {
        return;
    }
    let href = html_escape::decode_html_entities(content);
    if let Some(url) = resolve_http_url(base, &href, policy) {
        if og_image {
            push_unique_url(&mut acc.og_images, &url, MAX_PRIMARY_COVER_CANDIDATES);
        }
        if twitter_image {
            push_unique_url(&mut acc.twitter_images, &url, MAX_PRIMARY_COVER_CANDIDATES);
        }
        if fallback_score > 0 && !is_disallowed_fallback_icon_href(&href, None) {
            rank_icon(
                &mut acc.fallback_icons,
                fallback_score,
                &url,
                MAX_RANKED_FALLBACK_ICONS,
            );
        }
    }
}

fn apply_link_tag<'a>(
    acc: &mut HeadParseAcc<'a>,
    attrs: &'a str,
    base: &Url,
    policy: &FetchPolicy,
) {
    if acc.last_link_attrs == Some(attrs) {
        return;
    }
    acc.last_link_attrs = Some(attrs);
    let mut rel = None;
    let mut href = None;
    let mut sizes = None;
    let mut mime = None;
    for (name, value) in parse_tag_attributes(attrs) {
        if name.eq_ignore_ascii_case("rel") {
            rel = Some(value);
        } else if name.eq_ignore_ascii_case("href") {
            href = Some(value);
        } else if name.eq_ignore_ascii_case("sizes") {
            sizes = Some(value);
        } else if name.eq_ignore_ascii_case("type") {
            mime = Some(value);
        }
    }
    let Some((rel, raw_href)) = rel.zip(href).filter(|(rel, href)| {
        rel.len() <= MAX_CANDIDATE_URL_BYTES && href.len() <= MAX_CANDIDATE_URL_BYTES
    }) else {
        return;
    };
    let rel = html_escape::decode_html_entities(rel).to_ascii_lowercase();
    let href = html_escape::decode_html_entities(raw_href);
    let sizes = sizes
        .filter(|value| value.len() <= MAX_CANDIDATE_URL_BYTES)
        .map(html_escape::decode_html_entities);
    let mime = mime
        .filter(|value| value.len() <= MAX_CANDIDATE_URL_BYTES)
        .map(|value| html_escape::decode_html_entities(value).to_ascii_lowercase());
    let href = href.trim();
    let score = score_favicon_candidate(&rel, href, sizes.as_deref(), mime.as_deref());
    let fallback_score =
        score_fallback_icon_candidate(&rel, href, sizes.as_deref(), mime.as_deref());
    if can_rank_icon(&acc.favicons, score, MAX_FAVICON_CANDIDATES)
        || can_rank_icon(
            &acc.fallback_icons,
            fallback_score,
            MAX_RANKED_FALLBACK_ICONS,
        )
    {
        if acc
            .last_link_url
            .as_ref()
            .is_none_or(|(raw, _)| *raw != raw_href)
        {
            acc.last_link_url = Some((raw_href, resolve_http_url(base, href, policy)));
        }
        if let Some((_, Some(url))) = &acc.last_link_url {
            rank_icon(&mut acc.favicons, score, url, MAX_FAVICON_CANDIDATES);
            rank_icon(
                &mut acc.fallback_icons,
                fallback_score,
                url,
                MAX_RANKED_FALLBACK_ICONS,
            );
        }
    }
}

fn head_tags(html: &str) -> impl Iterator<Item = (&str, &str, Option<&str>)> {
    let bytes = html.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || loop {
        let tag_start = i + html[i..].find('<')?;
        if html[tag_start..].starts_with("<!--") {
            i = tag_start + 4 + html[tag_start + 4..].find("-->")? + 3;
            continue;
        }
        let name_start = tag_start + 1;
        let first = *bytes.get(name_start)?;
        if matches!(first, b'/' | b'!' | b'?') {
            i = find_tag_end(html, name_start)? + 1;
            continue;
        }
        let name_end = bytes[name_start..]
            .iter()
            .position(|byte| byte.is_ascii_whitespace() || matches!(*byte, b'>' | b'/'))?
            + name_start;
        let tag = &html[name_start..name_end];
        let tag_end = find_tag_end(html, name_end)?;
        let attrs = &html[name_end..tag_end];
        i = tag_end + 1;
        let closer = match first.to_ascii_lowercase() {
            b's' if tag.eq_ignore_ascii_case("script") => Some("</script>"),
            b's' if tag.eq_ignore_ascii_case("style") => Some("</style>"),
            b'n' if tag.eq_ignore_ascii_case("noscript") => Some("</noscript>"),
            _ => None,
        };
        if let Some(closer) = closer {
            i = find_tag_start(html, closer, i)? + closer.len();
        } else if tag.eq_ignore_ascii_case("title") {
            if let Some(end) = find_tag_start(html, "</title>", i) {
                let title = &html[i..end];
                i = end + "</title>".len();
                return Some((tag, attrs, Some(title)));
            }
        } else {
            return Some((tag, attrs, None));
        }
    })
}

pub(super) fn parse_html_head(html: &str, resolved_url: &Url) -> ParsedHeadMetadata {
    let end = find_tag_start(html, "</head>", 0).unwrap_or(html.len());
    let head = &html[..end];
    let policy = FetchPolicy {
        #[cfg(test)]
        allow_loopback: validate_url_host(
            resolved_url,
            &FetchPolicy {
                allow_loopback: true,
                ..FetchPolicy::default()
            },
        )
        .is_ok(),
        ..FetchPolicy::default()
    };
    // A base tag can appear after the candidates it applies to.
    let effective_base = find_tag_start(head, "<base", 0).and_then(|_| {
        head_tags(head)
            .filter(|(name, _, _)| name.eq_ignore_ascii_case("base"))
            .find_map(|(_, attrs, _)| {
                let (_, raw) = parse_tag_attributes(attrs)
                    .find(|(name, value)| name.eq_ignore_ascii_case("href") && !value.is_empty())?;
                if raw.len() > MAX_CANDIDATE_URL_BYTES {
                    return None;
                }
                let href = html_escape::decode_html_entities(raw);
                let base = resolved_url.join(href.trim()).ok()?;
                (base.as_str().len() <= MAX_CANDIDATE_URL_BYTES
                    && validate_url_host(&base, &policy).is_ok())
                .then_some(base)
            })
    });
    let base = effective_base.as_ref().unwrap_or(resolved_url);
    let mut acc = HeadParseAcc::default();
    for (name, attrs, title) in head_tags(head) {
        if let Some(title) = title {
            if acc.doc_title.is_none() {
                acc.doc_title = clean_title(title);
            }
        } else if name.eq_ignore_ascii_case("meta") {
            apply_meta_tag(&mut acc, attrs, base, &policy);
        } else if name.eq_ignore_ascii_case("link") {
            apply_link_tag(&mut acc, attrs, base, &policy);
        }
    }

    let mut image_urls = acc.og_images;
    for url in acc.twitter_images {
        if image_urls.len() == MAX_PRIMARY_COVER_CANDIDATES {
            break;
        }
        if !image_urls.contains(&url) {
            image_urls.push(url);
        }
    }
    let fallback_icon_urls = acc
        .fallback_icons
        .into_iter()
        .map(|(_, url)| url)
        .filter(|url| !image_urls.contains(url))
        .take(MAX_FALLBACK_ICON_CANDIDATES)
        .collect();
    let favicon_urls = acc.favicons.into_iter().map(|(_, url)| url).collect();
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

    if validate_url_host(url, policy).is_err() || has_sensitive_query_params(url) {
        return None;
    }
    let mut page = url.clone();
    page.set_fragment(None);
    strip_tracking_query_params(&mut page);
    let mut endpoint = Url::parse(base).ok()?;
    endpoint
        .query_pairs_mut()
        .append_pair("url", page.as_str())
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
        .as_deref()
        .and_then(|raw| resolve_http_url(&resolved, raw, policy));
    if title.is_none() && image.is_none() {
        None
    } else {
        Some((title, image))
    }
}

pub(super) fn should_defer_social_cover(
    resolved_url: &Url,
    parsed: &ParsedHeadMetadata,
    policy: &FetchPolicy,
) -> bool {
    parsed.title.is_some()
        && parsed.image_urls.is_empty()
        && (resolve_oembed_endpoint(resolved_url, policy).is_some()
            || (!parsed.has_structured_og && is_social_shell_host(resolved_url)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_and_duplicate_candidates_leave_room_for_later_images() {
        let base = Url::parse("https://example.com/page").unwrap();
        let long = "a".repeat(10_000);
        let html = format!(
            r#"<meta property="og:image" content="/{long}.png">
            <meta property="og:image" content="https://localhost/private.png">
            <meta property="og:image" content="/secret.png?access%5Ftoken=sample">
            <meta property="og:image" content="/cover.png?width=640&amp;utm_source=share">
            <meta property="og:image" content="/cover.png?width=640">
            <meta property="og:image" content="/second.png">
            <meta property="og:image" content="/signed.png?X-Amz-Signature=abc&amp;x=a%20b&amp;utm_source=x">
            <base href="https://cdn.example.com/assets/">
            <link rel="icon" href="/icon.png?utm_source=share">"#
        );
        let parsed = parse_html_head(&html, &base);
        assert_eq!(
            parsed.image_urls,
            [
                "https://cdn.example.com/cover.png?width=640",
                "https://cdn.example.com/second.png",
                "https://cdn.example.com/signed.png?X-Amz-Signature=abc&x=a%20b&utm_source=x",
            ]
        );
        assert_eq!(parsed.favicon_urls, ["https://cdn.example.com/icon.png"]);
    }

    #[test]
    fn ranks_unique_icons_with_late_base_and_keeps_og_priority() {
        let base = Url::parse("https://example.com/page").unwrap();
        let mut html = r#"<meta name="twitter:image" content="twitter.jpg">
            <meta property="og:image" content="og.png?utm_source=share">
            <meta itemprop="image" content="./og.png">
            <link rel="apple-touch-icon" sizes="180x180" href="first.png">"#
            .to_string();
        for index in 0..2_000 {
            html.push_str(&format!(
                r#"<link rel="apple-touch-icon" sizes="180x180" href="icon-{index}.png">"#
            ));
        }
        html.push_str(
            r#"<link rel="icon" href="late.png">
            <link rel="icon" sizes="64x64" href="late.png">
            <link rel="apple-touch-icon" sizes="512x512" href="first.png">
            <base href="https://cdn.example.com/assets/">"#,
        );
        let parsed = parse_html_head(&html, &base);
        assert_eq!(
            parsed.image_urls,
            [
                "https://cdn.example.com/assets/og.png",
                "https://cdn.example.com/assets/twitter.jpg",
            ]
        );
        assert_eq!(
            parsed.fallback_icon_urls,
            [
                "https://cdn.example.com/assets/first.png",
                "https://cdn.example.com/assets/icon-0.png",
            ]
        );
        assert_eq!(
            parsed.favicon_urls,
            [
                "https://cdn.example.com/assets/late.png",
                "https://cdn.example.com/assets/first.png",
                "https://cdn.example.com/assets/icon-0.png",
            ]
        );
    }

    #[test]
    fn title_cleanup_collapses_decoded_whitespace_and_bounds_unicode() {
        let url = Url::parse("https://example.com/").unwrap();
        let html = format!(
            r#"<meta property="og:title" content="&nbsp;标题&#10;&amp;amp; {}">"#,
            "界 ".repeat(MAX_TITLE_CHARS * 10),
        );
        let title = parse_html_head(&html, &url).title.unwrap();
        assert!(title.starts_with("标题 &amp; 界 界"));
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(clean_title("  &nbsp; &#9;  "), None);
    }

    #[test]
    fn defers_only_existing_titles_with_missing_primary_images_and_a_fallback() {
        let policy = FetchPolicy::default();
        let youtube = Url::parse("https://www.youtube.com/watch?v=video&si=share#time").unwrap();
        let social = Url::parse("https://x.com/example/status/1").unwrap();
        let ordinary = Url::parse("https://example.com/page").unwrap();
        let titled = ParsedHeadMetadata {
            title: Some("Video".into()),
            ..ParsedHeadMetadata::default()
        };
        assert!(should_defer_social_cover(&youtube, &titled, &policy));
        assert!(should_defer_social_cover(&social, &titled, &policy));
        assert!(!should_defer_social_cover(&ordinary, &titled, &policy));
        let endpoint = resolve_oembed_endpoint(&youtube, &policy).unwrap();
        assert_eq!(
            endpoint
                .query_pairs()
                .find(|(key, _)| key == "url")
                .unwrap()
                .1,
            "https://www.youtube.com/watch?v=video"
        );
        let sensitive = Url::parse("https://www.youtube.com/watch?v=video&%74oken=sample").unwrap();
        assert!(resolve_oembed_endpoint(&sensitive, &policy).is_none());
        let covered = ParsedHeadMetadata {
            title: titled.title.clone(),
            image_urls: vec!["https://example.com/cover.jpg".into()],
            ..ParsedHeadMetadata::default()
        };
        assert!(!should_defer_social_cover(&youtube, &covered, &policy));
        assert!(!should_defer_social_cover(
            &youtube,
            &ParsedHeadMetadata::default(),
            &policy
        ));
        let structured = ParsedHeadMetadata {
            has_structured_og: true,
            ..titled
        };
        assert!(!should_defer_social_cover(&social, &structured, &policy));
        assert!(should_defer_social_cover(&youtube, &structured, &policy));
    }
}
