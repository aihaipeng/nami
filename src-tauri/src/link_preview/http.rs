use super::{
    CONNECT_TIMEOUT, DNS_CHECK_TIMEOUT, HTML_ACCEPT, IDLE_POOL_TIMEOUT, IMAGE_ACCEPT,
    INITIAL_BODY_CAP, JSON_ACCEPT, MAX_CACHED_CLIENTS, MAX_IDLE_PER_HOST, MAX_PREALLOC_BODY_CAP,
    MAX_REDIRECTS, NEGATIVE_STRUCTURAL_TTL_SECS, NEGATIVE_TRANSIENT_TTL_SECS, SAFARI_USER_AGENT,
};
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    header, redirect, Client, StatusCode, Url,
};
use std::{
    collections::HashSet,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::sync::Semaphore;

const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "access_token",
    "id_token",
    "refresh_token",
    "auth",
    "auth_token",
    "authorization",
    "api_key",
    "apikey",
    "x_api_key",
    "secret",
    "client_secret",
    "password",
    "passwd",
    "pwd",
    "session",
    "session_id",
    "sessionid",
    "sid",
    "jwt",
    "bearer",
    "credential",
    "credentials",
    "otp",
    "code",
    "reset_token",
    "verify_token",
    "magic_token",
    "oauth_token",
    "oauth_verifier",
    "private_token",
    "passphrase",
    "saml_response",
    "samlresponse",
    "client_assertion",
    "access_key",
    "access_key_id",
    "secret_key",
    "csrf",
    "xsrf",
];

// These query fields can be required to download a signed image.
const IMAGE_SIGNATURE_QUERY_KEYS: &[&str] = &[
    "token",
    "sig",
    "signature",
    "hmac",
    "key_pair_id",
    "awsaccess_key_id",
    "awsaccesskeyid",
    "google_access_id",
    "x_amz_signature",
    "x_amz_credential",
    "x_amz_security_token",
    "x_goog_signature",
    "x_goog_credential",
    "x_goog_security_token",
    "hdnea",
    "hdnts",
    "__token__",
];

const SENSITIVE_QUERY_SUFFIXES: &[&str] = &[
    "_token",
    "_secret",
    "_signature",
    "_apikey",
    "_api_key",
    "_password",
    "_passwd",
    "_credential",
];

// Keep common tracking keys aligned with the clipboard URL cleanup.
const TRACKING_QUERY_KEYS: &[&str] = &[
    "fbclid",
    "gclid",
    "gbraid",
    "wbraid",
    "dclid",
    "msclkid",
    "twclid",
    "ttclid",
    "srsltid",
    "gad_source",
    "gad_campaignid",
    "yclid",
    "li_fat_id",
    "mc_cid",
    "mc_eid",
    "mkt_unsubscribe",
    "mkt_tok",
    "igshid",
    "igsh",
    "mibextid",
    "_branch_match_id",
    "_branch_referrer",
    "si",
    "spm",
    "spm_id_from",
    "from_spmid",
    "vd_source",
    "share_source",
    "share_medium",
    "share_plat",
    "share_session_id",
    "share_tag",
    "share_times",
    "share_from",
    "is_story_h5",
    "buvid",
    "up_id",
    "ref_src",
    "ref_url",
    "_hsenc",
    "_hsmi",
    "oly_anon_id",
    "oly_enc_id",
    "rb_clickid",
    "wickedid",
    "s_kwcid",
    "ef_id",
    "guccounter",
    "guce_referrer",
    "guce_referrer_sig",
];

const BLOCKED_LOCAL_HOST_SUFFIXES: &[&str] = &[
    ".localhost",
    ".local",
    ".internal",
    ".arpa",
    ".localdomain",
    ".lan",
    ".corp",
    ".intranet",
    ".ts.net",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum FetchErrorKind {
    Blocked(&'static str),
    Structural(&'static str),
    Transient(&'static str),
}

impl FetchErrorKind {
    pub(super) fn negative_ttl_secs(&self) -> Option<u64> {
        match self {
            Self::Blocked(_) => None,
            Self::Structural(_) => Some(NEGATIVE_STRUCTURAL_TTL_SECS),
            Self::Transient(_) => Some(NEGATIVE_TRANSIENT_TTL_SECS),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct FetchPolicy {
    pub(super) writes: super::CacheTicket,
    #[cfg(test)]
    pub(super) allow_loopback: bool,
    #[cfg(test)]
    pub(super) oembed_override: Option<String>,
    #[cfg(test)]
    pub(super) dns_override: Option<fn(&str) -> Vec<IpAddr>>,
}

fn policy_allow_loopback(policy: &FetchPolicy) -> bool {
    #[cfg(test)]
    {
        policy.allow_loopback
    }
    #[cfg(not(test))]
    {
        let _ = policy;
        false
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) enum PageValidator {
    Etag(String),
    Modified(String),
}

impl PageValidator {
    pub(super) fn from_headers(headers: &header::HeaderMap) -> Option<Self> {
        let read = |key| {
            headers
                .get(key)
                .and_then(|v| v.to_str().ok())
                .filter(|v| !v.is_empty() && v.len() <= 256)
                .map(str::to_owned)
        };
        read(header::ETAG)
            .map(Self::Etag)
            .or_else(|| read(header::LAST_MODIFIED).map(Self::Modified))
    }
}

#[derive(Clone, Debug)]
pub(super) struct RedirectOptions<'a> {
    pub(super) max_redirects: usize,
    pub(super) total_timeout: Duration,
    pub(super) user_agent: &'a str,
    pub(super) accept: &'a str,
    pub(super) referer: Option<&'a str>,
    pub(super) validator: Option<&'a PageValidator>,
    pub(super) check_sensitive_query: bool,
}

impl<'a> RedirectOptions<'a> {
    pub(super) fn html(total_timeout: Duration, user_agent: &'a str) -> Self {
        Self {
            max_redirects: MAX_REDIRECTS,
            validator: None,
            total_timeout,
            user_agent,
            accept: HTML_ACCEPT,
            referer: None,
            check_sensitive_query: true,
        }
    }

    pub(super) fn image(total_timeout: Duration, referer: Option<&'a str>) -> Self {
        Self {
            max_redirects: MAX_REDIRECTS,
            validator: None,
            total_timeout,
            user_agent: SAFARI_USER_AGENT,
            accept: IMAGE_ACCEPT,
            referer,
            check_sensitive_query: false,
        }
    }

    pub(super) fn json(total_timeout: Duration) -> Self {
        Self {
            max_redirects: MAX_REDIRECTS,
            validator: None,
            total_timeout,
            user_agent: SAFARI_USER_AGENT,
            accept: JSON_ACCEPT,
            referer: None,
            check_sensitive_query: true,
        }
    }
}

pub(super) const MAX_CONCURRENT_DNS_LOOKUPS: usize = 8;

static DNS_RESOLVE_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

pub(super) fn dns_resolve_semaphore() -> &'static Arc<Semaphore> {
    DNS_RESOLVE_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_DNS_LOOKUPS)))
}

pub(super) async fn resolve_with_dns_semaphore<F>(
    semaphore: &Arc<Semaphore>,
    timeout: Duration,
    lookup_fn: F,
) -> Result<Vec<IpAddr>, FetchErrorKind>
where
    F: FnOnce() -> std::io::Result<Vec<IpAddr>> + Send + 'static,
{
    let deadline = tokio::time::Instant::now() + timeout;
    let Ok(Ok(permit)) = tokio::time::timeout_at(deadline, semaphore.clone().acquire_owned()).await
    else {
        return Err(FetchErrorKind::Transient("dns_failed"));
    };

    let lookup = tokio::time::timeout_at(
        deadline,
        tauri::async_runtime::spawn_blocking(move || {
            let _permit = permit;
            lookup_fn()
        }),
    )
    .await;

    match lookup {
        Ok(Ok(Ok(ips))) if !ips.is_empty() => Ok(ips),
        _ => Err(FetchErrorKind::Transient("dns_failed")),
    }
}

async fn resolve_host_ips_for_policy(
    domain: String,
    #[cfg(test)] dns_override: Option<fn(&str) -> Vec<IpAddr>>,
) -> Result<Vec<IpAddr>, FetchErrorKind> {
    #[cfg(test)]
    if let Some(override_fn) = dns_override {
        let ips = override_fn(&domain);
        if ips.is_empty() {
            return Err(FetchErrorKind::Transient("dns_failed"));
        }
        return Ok(ips);
    }

    resolve_with_dns_semaphore(dns_resolve_semaphore(), DNS_CHECK_TIMEOUT, move || {
        (domain.as_str(), 0u16)
            .to_socket_addrs()
            .map(|iter| iter.map(|addr| addr.ip()).collect::<Vec<_>>())
    })
    .await
}

fn validate_resolved_ips(ips: &[IpAddr], allow_loopback: bool) -> bool {
    if ips.is_empty() {
        return false;
    }
    if allow_loopback {
        ips.iter().all(|ip| ip.is_loopback())
    } else {
        is_dns_resolved_ips_allowed(ips)
    }
}

fn validate_literal_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    if allow_loopback {
        ip.is_loopback()
    } else {
        is_public_ip(ip)
    }
}

async fn verify_target_host_dns(url: &Url, policy: &FetchPolicy) -> Result<(), FetchErrorKind> {
    let Some(raw_host) = url.host_str() else {
        return Err(FetchErrorKind::Blocked("missing_host"));
    };
    let host = raw_host.trim_end_matches('.');
    let allow_loopback = policy_allow_loopback(policy);

    if let Some(ip) = parse_host_ip(host) {
        return validate_literal_ip(ip, allow_loopback)
            .then_some(())
            .ok_or(FetchErrorKind::Blocked("private_dns_target"));
    }

    let ips = resolve_host_ips_for_policy(
        host.to_string(),
        #[cfg(test)]
        policy.dns_override,
    )
    .await?;
    if !validate_resolved_ips(&ips, allow_loopback) {
        return Err(FetchErrorKind::Blocked("private_dns_target"));
    }
    Ok(())
}

pub(super) struct SafePublicResolver {
    pub(super) allow_loopback: bool,
    #[cfg(test)]
    pub(super) dns_override: Option<fn(&str) -> Vec<IpAddr>>,
}

impl Resolve for SafePublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let domain = name.as_str().to_string();
        let allow_loopback = self.allow_loopback;
        #[cfg(test)]
        let dns_override = self.dns_override;
        Box::pin(async move {
            if let Some(ip) = parse_host_ip(&domain) {
                if !validate_literal_ip(ip, allow_loopback) {
                    return Err(Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "private_dns_target",
                    )) as _);
                }
                let addrs: Addrs = Box::new(std::iter::once(SocketAddr::new(ip, 0)));
                return Ok(addrs);
            }

            match resolve_host_ips_for_policy(
                domain,
                #[cfg(test)]
                dns_override,
            )
            .await
            {
                Ok(ips) => {
                    if !validate_resolved_ips(&ips, allow_loopback) {
                        return Err(Box::new(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "private_dns_target",
                        )) as _);
                    }
                    let addrs: Addrs = Box::new(ips.into_iter().map(|ip| SocketAddr::new(ip, 0)));
                    Ok(addrs)
                }
                Err(_) => Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "dns_failed",
                )) as _),
            }
        })
    }
}

fn is_blocked_dns_error(err: &reqwest::Error) -> bool {
    let mut source = std::error::Error::source(err);
    while let Some(current) = source {
        if let Some(io_err) = current.downcast_ref::<std::io::Error>() {
            if io_err.kind() == std::io::ErrorKind::PermissionDenied {
                return true;
            }
        }
        source = current.source();
    }
    false
}

pub(crate) fn canonical_favicon_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.len() > 253
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.chars().any(char::is_whitespace)
    {
        return None;
    }
    let host = if trimmed == "youtu.be" {
        "youtube.com".to_string()
    } else {
        trimmed
    };
    if !is_valid_public_hostname(&host) {
        return None;
    }
    Some(host)
}

pub(crate) fn is_valid_hex_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn normalize_query_key(key: &str) -> String {
    key.trim()
        .chars()
        .map(|ch| {
            if ch == '-' || ch.is_whitespace() {
                '_'
            } else {
                ch.to_ascii_lowercase()
            }
        })
        .collect()
}

fn is_tracking_query_key(key: &str) -> bool {
    let key = normalize_query_key(key.split_once('[').map_or(key, |(name, _)| name));
    key.starts_with("utm_") || TRACKING_QUERY_KEYS.contains(&key.as_str())
}

fn is_image_signature_query_key(key: &str) -> bool {
    IMAGE_SIGNATURE_QUERY_KEYS.contains(&normalize_query_key(key).as_str())
}

fn is_sensitive_query_key(key: &str) -> bool {
    key.split(['[', ']']).any(|part| {
        let key = normalize_query_key(part);
        SENSITIVE_QUERY_KEYS.contains(&key.as_str())
            || (!key.contains('_')
                && SENSITIVE_QUERY_KEYS
                    .iter()
                    .any(|known| known.bytes().filter(|&byte| byte != b'_').eq(key.bytes())))
            || IMAGE_SIGNATURE_QUERY_KEYS.contains(&key.as_str())
            || SENSITIVE_QUERY_SUFFIXES
                .iter()
                .any(|suffix| key.ends_with(suffix))
    })
}

pub(super) fn strip_tracking_query_params(url: &mut Url) {
    let Some(query) = url.query() else {
        return;
    };
    let Some(first_tracking) = url
        .query_pairs()
        .position(|(key, _)| is_tracking_query_key(&key))
    else {
        return;
    };
    let mut cleaned = String::with_capacity(query.len());
    let raw_pairs = query.split('&').filter(|pair| !pair.is_empty());
    for (index, (raw, (key, _))) in raw_pairs.zip(url.query_pairs()).enumerate() {
        if index >= first_tracking && is_tracking_query_key(&key) {
            continue;
        }
        if !cleaned.is_empty() {
            cleaned.push('&');
        }
        cleaned.push_str(raw);
    }
    url.set_query((!cleaned.is_empty()).then_some(&cleaned));
}

pub(crate) fn normalize_link_url(raw: &str) -> Option<Url> {
    let mut parsed = nami::clipboard::classify::parse_link(raw)?;
    if !parsed.http_previewable {
        return None;
    }
    // Fragments are never sent over HTTP; strip before hashing or requesting.
    parsed.url.set_fragment(None);
    Some(parsed.url)
}

pub(super) fn prepare_preview_url(raw: &str, policy: &FetchPolicy) -> Option<Url> {
    let mut url = normalize_link_url(raw)?;
    prepare_request_url(&mut url, true, policy).ok()?;
    Some(url)
}

pub(super) fn has_sensitive_query_params(url: &Url) -> bool {
    url.query_pairs()
        .any(|(key, _)| is_sensitive_query_key(&key))
}

fn prepare_request_url(
    url: &mut Url,
    check_sensitive_query: bool,
    policy: &FetchPolicy,
) -> Result<(), FetchErrorKind> {
    validate_url_host(url, policy).map_err(FetchErrorKind::Blocked)?;
    url.set_fragment(None);
    let mut signed = false;
    for (key, _) in url.query_pairs() {
        if !check_sensitive_query && is_image_signature_query_key(&key) {
            signed = true;
        } else if is_sensitive_query_key(&key) {
            return Err(FetchErrorKind::Blocked("sensitive_query"));
        }
    }
    // The full query can be covered by a signature, including ordering and escapes.
    if !signed {
        strip_tracking_query_params(url);
    }
    Ok(())
}

pub(super) fn prepare_image_url(url: &mut Url, policy: &FetchPolicy) -> Result<(), FetchErrorKind> {
    prepare_request_url(url, false, policy)
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    if a == 0 || a == 10 || a == 127 || a >= 224 {
        return false;
    }
    if a == 100 && (b & 0xc0) == 64 {
        return false;
    }
    if a == 169 && b == 254 {
        return false;
    }
    if a == 172 && (b & 0xf0) == 16 {
        return false;
    }
    if a == 192 && b == 168 {
        return false;
    }
    if a == 192 && b == 0 && (c == 0 || c == 2) {
        return false;
    }
    if a == 192 && b == 88 && c == 99 {
        return false;
    }
    if a == 198 && (b & 0xfe) == 18 {
        return false;
    }
    if (a == 198 && b == 51 && c == 100) || (a == 203 && b == 0 && c == 113) {
        return false;
    }
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_public_ipv4(mapped);
    }
    let seg = ip.segments();
    // The well-known NAT64 prefix is safe only when the embedded IPv4 target is public.
    if seg[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let octets = ip.octets();
        return is_public_ipv4(Ipv4Addr::new(
            octets[12], octets[13], octets[14], octets[15],
        ));
    }
    // Global unicast, excluding documentation and legacy transition ranges.
    seg[0] & 0xe000 == 0x2000
        && seg[0] != 0x2002
        && !(seg[0] == 0x2001 && matches!(seg[1], 0 | 0x0db8))
        && !(seg[0] == 0x3fff && seg[1] & 0xf000 == 0)
}

pub(crate) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

/// Local TUN Fake-IP proxies (Surge, Clash, Mihomo, sing-box, Shadowrocket) map public domains to
/// RFC 2544 benchmark addresses `198.18.0.0/15` (and optionally `fc00::/18` for dual-stack IPv6).
/// Literal URLs targeting those IPs remain rejected by `validate_url_host`; only DNS results for
/// already-validated public hostnames may resolve into the Fake-IP range.
fn is_fake_ip_v4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 198 && (b & 0xfe) == 18
}

fn is_fake_ip_v6(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    seg[0] == 0xfc00 && (seg[1] & 0xc000) == 0
}

pub(super) fn is_dns_resolved_ips_allowed(ips: &[IpAddr]) -> bool {
    if ips.is_empty() {
        return false;
    }
    let has_fake_ipv4 = ips
        .iter()
        .any(|ip| matches!(ip, IpAddr::V4(v4) if is_fake_ip_v4(*v4)));
    ips.iter().all(|ip| match *ip {
        IpAddr::V4(v4) => is_public_ipv4(v4) || is_fake_ip_v4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6) || (has_fake_ipv4 && is_fake_ip_v6(v6)),
    })
}

fn is_valid_public_hostname(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty() || lower.len() > 253 {
        return false;
    }
    if let Some(ip) = parse_host_ip(&lower) {
        return is_public_ip(ip);
    }
    if !lower.contains('.')
        || lower == "localhost"
        || BLOCKED_LOCAL_HOST_SUFFIXES
            .iter()
            .any(|suffix| lower.ends_with(suffix))
    {
        return false;
    }
    lower.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

fn parse_host_ip(host: &str) -> Option<IpAddr> {
    if host.starts_with('[') && host.ends_with(']') {
        host[1..host.len() - 1]
            .parse::<Ipv6Addr>()
            .ok()
            .map(IpAddr::V6)
    } else {
        host.parse::<IpAddr>().ok()
    }
}

pub(super) fn validate_url_host(url: &Url, policy: &FetchPolicy) -> Result<(), &'static str> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("unsupported_scheme");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("credentials_rejected");
    }
    let Some(host) = url.host_str() else {
        return Err("missing_host");
    };
    #[cfg(test)]
    if policy.allow_loopback {
        if let Some(ip) = parse_host_ip(host) {
            return ip.is_loopback().then_some(()).ok_or("test_loopback_only");
        }
        return host
            .eq_ignore_ascii_case("localhost")
            .then_some(())
            .ok_or("test_loopback_only");
    }
    #[cfg(not(test))]
    let _ = policy;

    if let Some(ip) = parse_host_ip(host) {
        return is_public_ip(ip).then_some(()).ok_or("private_ip");
    }
    is_valid_public_hostname(host)
        .then_some(())
        .ok_or("private_host")
}

#[derive(Clone)]
pub(super) struct SafeHttpClient {
    inner: Client,
    proxy: nami::net_proxy::SystemProxyConfig,
    uses_proxy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ClientCacheKey {
    pub(super) proxy: nami::net_proxy::SystemProxyConfig,
    pub(super) pinned_resolver: bool,
    pub(super) allow_loopback: bool,
}

pub(super) fn http_client_pool() -> &'static Mutex<Vec<(ClientCacheKey, Client)>> {
    static CLIENTS: OnceLock<Mutex<Vec<(ClientCacheKey, Client)>>> = OnceLock::new();
    CLIENTS.get_or_init(|| Mutex::new(Vec::new()))
}

pub(crate) fn clear_http_clients() {
    nami::lock_or_recover(http_client_pool()).clear();
}

pub(super) fn build_client_cache_key(
    proxy: &nami::net_proxy::SystemProxyConfig,
    policy: &FetchPolicy,
) -> ClientCacheKey {
    let allow_loopback = policy_allow_loopback(policy);
    let uses_proxy = proxy.has_proxy();
    // Always pin SafePublicResolver for direct connections so DNS SSRF validation is enforced.
    let pinned_resolver = allow_loopback || !uses_proxy;
    ClientCacheKey {
        proxy: if allow_loopback {
            nami::net_proxy::SystemProxyConfig::default()
        } else {
            proxy.clone()
        },
        pinned_resolver,
        allow_loopback,
    }
}

pub(super) fn http_client(
    proxy: &nami::net_proxy::SystemProxyConfig,
    policy: &FetchPolicy,
) -> Result<SafeHttpClient, FetchErrorKind> {
    let pool = http_client_pool();
    let allow_loopback = policy_allow_loopback(policy);
    let uses_proxy = proxy.has_proxy();
    let key = build_client_cache_key(proxy, policy);
    let pinned_resolver = key.pinned_resolver;

    #[cfg(test)]
    let bypass_pool = policy.dns_override.is_some() || (allow_loopback && uses_proxy);
    #[cfg(not(test))]
    let bypass_pool = false;

    if !bypass_pool {
        let mut guard = nami::lock_or_recover(pool);
        if let Some(pos) = guard.iter().position(|(cached_key, _)| *cached_key == key) {
            let entry = guard.remove(pos);
            let client = entry.1.clone();
            guard.push(entry);
            return Ok(SafeHttpClient {
                inner: client,
                proxy: proxy.clone(),
                uses_proxy,
            });
        }
    }

    let mut builder = Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .pool_max_idle_per_host(MAX_IDLE_PER_HOST)
        .pool_idle_timeout(IDLE_POOL_TIMEOUT)
        .http2_max_header_list_size(64 * 1024)
        .redirect(redirect::Policy::none())
        .no_proxy();

    #[cfg(test)]
    let dns_override = policy.dns_override;

    if let Some(proxy_cfg) = proxy.to_reqwest_proxy() {
        builder = builder.proxy(proxy_cfg);
    }
    if pinned_resolver {
        builder = builder.dns_resolver(Arc::new(SafePublicResolver {
            allow_loopback,
            #[cfg(test)]
            dns_override,
        }));
    }

    let client = builder
        .build()
        .map_err(|_| FetchErrorKind::Transient("http_client"))?;

    if !bypass_pool {
        let insert = || {
            let mut guard = nami::lock_or_recover(pool);
            guard.retain(|(cached_key, _)| *cached_key != key);
            if guard.len() >= MAX_CACHED_CLIENTS {
                guard.remove(0);
            }
            guard.push((key, client.clone()));
        };
        #[cfg(test)]
        super::cache::with_global_cache_state_shared(insert);
        #[cfg(not(test))]
        insert();
    }
    Ok(SafeHttpClient {
        inner: client,
        proxy: proxy.clone(),
        uses_proxy,
    })
}

pub(super) fn is_followable_redirect(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    )
}

pub(super) fn validate_redirect_step(
    current: &Url,
    location: &str,
    seen_https: bool,
    visited: &HashSet<String>,
    check_sensitive_query: bool,
    policy: &FetchPolicy,
) -> Result<Url, FetchErrorKind> {
    let trimmed = location.trim();
    if trimmed.is_empty() {
        return Err(FetchErrorKind::Structural("redirect_missing_location"));
    }
    let mut next = current
        .join(trimmed)
        .map_err(|_| FetchErrorKind::Structural("redirect_invalid"))?;
    prepare_request_url(&mut next, check_sensitive_query, policy)?;
    if seen_https && next.scheme() == "http" {
        return Err(FetchErrorKind::Blocked("https_downgrade"));
    }
    if visited.contains(next.as_str()) {
        return Err(FetchErrorKind::Structural("redirect_loop"));
    }
    Ok(next)
}

pub(super) async fn get_following_safe_redirects(
    client: &SafeHttpClient,
    initial_url: Url,
    opts: &RedirectOptions<'_>,
    policy: &FetchPolicy,
) -> Result<(Url, reqwest::Response), FetchErrorKind> {
    let deadline = tokio::time::Instant::now() + opts.total_timeout;
    let run = async {
        let mut current = initial_url;
        prepare_request_url(&mut current, opts.check_sensitive_query, policy)?;
        let mut visited: HashSet<String> = HashSet::with_capacity(opts.max_redirects + 1);
        let mut seen_https = false;

        for hop in 0..=opts.max_redirects {
            let allow_loopback = policy_allow_loopback(policy);
            // When a system proxy is configured, hosts bypassed via NO_PROXY (or unmatched
            // schemes) would otherwise connect directly without SafePublicResolver. Route
            // bypassed direct hops through a pinned direct client to eliminate DNS-rebinding TOCTOU.
            let hop_via_proxy = !allow_loopback
                && client.uses_proxy
                && client.proxy.proxy_for_url(&current).is_some();
            if hop_via_proxy {
                verify_target_host_dns(&current, policy).await?;
            }
            let direct_hop_client = if !allow_loopback && client.uses_proxy && !hop_via_proxy {
                Some(http_client(
                    &nami::net_proxy::SystemProxyConfig::default(),
                    policy,
                )?)
            } else {
                None
            };
            let request_client = direct_hop_client
                .as_ref()
                .map_or(&client.inner, |direct| &direct.inner);
            seen_https |= current.scheme() == "https";
            visited.insert(current.as_str().to_string());

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(FetchErrorKind::Transient("timeout"));
            }

            let mut req = request_client
                .get(current.clone())
                .timeout(remaining)
                .header(header::USER_AGENT, opts.user_agent)
                .header(header::ACCEPT, opts.accept)
                .header(header::ACCEPT_LANGUAGE, "en-US,en;q=0.9");
            if hop == 0 {
                // Never send a site's validator to a redirect destination.
                if let Some(validator) = opts.validator {
                    req = match validator {
                        PageValidator::Etag(tag) => req.header(header::IF_NONE_MATCH, tag),
                        PageValidator::Modified(date) => {
                            req.header(header::IF_MODIFIED_SINCE, date)
                        }
                    };
                }
                if let Some(referer) = opts.referer.and_then(origin_referer) {
                    req = req.header(header::REFERER, referer);
                }
            }

            let response = req.send().await.map_err(|err| {
                if err.is_connect() {
                    nami::net_proxy::invalidate_system_proxy_cache();
                }
                if is_blocked_dns_error(&err) {
                    FetchErrorKind::Blocked("private_dns_target")
                } else if err.is_timeout() {
                    FetchErrorKind::Transient("timeout")
                } else {
                    FetchErrorKind::Transient("network_error")
                }
            })?;

            let status = response.status();
            if is_followable_redirect(status) {
                if hop >= opts.max_redirects {
                    return Err(FetchErrorKind::Structural("too_many_redirects"));
                }
                let Some(location) = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                else {
                    return Err(FetchErrorKind::Structural("redirect_missing_location"));
                };
                current = validate_redirect_step(
                    &current,
                    location,
                    seen_https,
                    &visited,
                    opts.check_sensitive_query,
                    policy,
                )?;
                continue;
            }

            if status == StatusCode::OK
                || (status == StatusCode::NOT_MODIFIED && hop == 0 && opts.validator.is_some())
            {
                return Ok((current, response));
            }
            if status == StatusCode::FORBIDDEN {
                return Err(FetchErrorKind::Transient("http_status_403"));
            }
            if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                return Err(FetchErrorKind::Transient("http_status"));
            }
            return Err(FetchErrorKind::Structural("http_status"));
        }
        Err(FetchErrorKind::Structural("too_many_redirects"))
    };

    tokio::time::timeout(opts.total_timeout, run)
        .await
        .map_err(|_| FetchErrorKind::Transient("timeout"))?
}

fn origin_referer(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_path("/");
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

pub(super) async fn read_bounded_bytes(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, FetchErrorKind> {
    if let Some(len) = response.content_length() {
        if len > max_bytes as u64 {
            return Err(FetchErrorKind::Structural("response_too_large"));
        }
    }
    let initial = response
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .map_or(INITIAL_BODY_CAP, |len| len.min(MAX_PREALLOC_BODY_CAP))
        .min(max_bytes);
    let mut buffer = Vec::with_capacity(initial);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| FetchErrorKind::Transient("read_error"))?
    {
        if buffer.len().saturating_add(chunk.len()) > max_bytes {
            return Err(FetchErrorKind::Structural("response_too_large"));
        }
        buffer.extend_from_slice(&chunk);
    }
    if buffer.is_empty() {
        return Err(FetchErrorKind::Structural("empty_body"));
    }
    Ok(buffer)
}

fn canonical_display_host(url: &Url) -> Option<String> {
    let raw = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    Some(raw.strip_prefix("www.").unwrap_or(&raw).to_string())
}

pub(super) fn cross_domain_final_url(origin: &Url, resolved: &Url) -> Option<String> {
    let origin_host = canonical_display_host(origin)?;
    let final_host = canonical_display_host(resolved)?;
    if origin_host == final_host {
        return None;
    }
    if has_sensitive_query_params(resolved) {
        return None;
    }
    let mut cleaned = resolved.clone();
    cleaned.set_fragment(None);
    strip_tracking_query_params(&mut cleaned);
    Some(cleaned.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_long_clipboard_links_with_unicode_paths() {
        let policy = FetchPolicy::default();
        for count in [1_000, 2_900] {
            let raw = format!("https://example.com/{}", "界".repeat(count));
            let expected = normalize_link_url(&raw).unwrap();
            assert!(expected.as_str().len() > 8 * 1024);
            let preview = prepare_preview_url(&raw, &policy).unwrap();
            assert_eq!(preview, expected);
            let start = Url::parse("https://example.com/").unwrap();
            assert_eq!(
                validate_redirect_step(
                    &start,
                    expected.as_str(),
                    true,
                    &HashSet::new(),
                    true,
                    &policy,
                ),
                Ok(expected)
            );
        }
    }

    #[test]
    fn detects_decoded_sensitive_query_keys() {
        let origin = Url::parse("https://example.org/").unwrap();
        let policy = FetchPolicy::default();
        for key in [
            "%74oken",
            "%20Access%2DToken%20",
            "client+secret",
            "accessToken",
            "auth%5Btoken%5D",
        ] {
            let url = Url::parse(&format!("https://example.com/?{key}=sample")).unwrap();
            assert!(has_sensitive_query_params(&url), "{key}");
            assert!(
                prepare_preview_url(url.as_str(), &policy).is_none(),
                "{key}"
            );
            assert!(cross_domain_final_url(&origin, &url).is_none(), "{key}");
        }
    }

    #[test]
    fn redirect_filters_tracking_without_reserializing_other_params() {
        let current = Url::parse("https://example.com/start").unwrap();
        let resolved = validate_redirect_step(
            &current,
            "/article?tag=a%20b&flag&%55TM_Source=share&tag=%2f",
            true,
            &HashSet::new(),
            true,
            &FetchPolicy::default(),
        )
        .unwrap();
        assert_eq!(
            resolved.as_str(),
            "https://example.com/article?tag=a%20b&flag&tag=%2f"
        );

        let visited = HashSet::from([current.to_string()]);
        assert_eq!(
            validate_redirect_step(
                &current,
                "?%75tm_medium=share",
                true,
                &visited,
                true,
                &FetchPolicy::default(),
            ),
            Err(FetchErrorKind::Structural("redirect_loop"))
        );
    }

    #[test]
    fn preserves_signed_asset_queries_but_rejects_other_sensitive_image_keys() {
        let base = Url::parse("https://example.com/").unwrap();
        let policy = FetchPolicy::default();
        let signed = "https://cdn.example.com/image.png?X-Amz-Signature=abc&X-Amz-Credential=a%2fb&utm_source=x&x=a%20b";
        let redirect = |location, strict| {
            validate_redirect_step(&base, location, true, &HashSet::new(), strict, &policy)
        };
        let resolved = redirect(signed, false).unwrap();
        assert_eq!(resolved.as_str(), signed);
        assert!(has_sensitive_query_params(&resolved));
        assert_eq!(
            redirect(signed, true),
            Err(FetchErrorKind::Blocked("sensitive_query"))
        );
        assert_eq!(
            redirect("/image.png?signature=abc&access%5ftoken=sample", false),
            Err(FetchErrorKind::Blocked("sensitive_query"))
        );
        assert_eq!(
            origin_referer("https://example.com:8443/path?token=sample#fragment").as_deref(),
            Some("https://example.com:8443/")
        );
    }

    #[test]
    fn rejects_non_public_ipv6_destinations() {
        for host in ["64:ff9b:1::1", "64:ff9b::192.168.0.1", "2002::1", "3fff::1"] {
            let ip = host.parse::<IpAddr>().unwrap();
            assert!(!is_public_ip(ip), "{host}");
        }
        assert!(is_public_ip("64:ff9b::8.8.8.8".parse().unwrap()));
    }
}
