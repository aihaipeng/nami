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
    "token",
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
    "sig",
    "signature",
    "x_amz_signature",
    "x_amz_credential",
    "x_amz_security_token",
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
    "private_token",
    "passphrase",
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

/// Mirrors `TRACKING_PARAMS` in `src/clipboard/smartDetail.ts` so preview requests and cache keys
/// stay privacy-preserving and deduplicated without altering stored clipboard text.
const TRACKING_QUERY_KEYS: &[&str] = &[
    "fbclid",
    "gclid",
    "gbraid",
    "wbraid",
    "dclid",
    "msclkid",
    "twclid",
    "ttclid",
    "yclid",
    "li_fat_id",
    "mc_cid",
    "mc_eid",
    "igshid",
    "igsh",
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
    "mkt_tok",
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

#[derive(Clone, Debug)]
pub(super) struct RedirectOptions<'a> {
    pub(super) max_redirects: usize,
    pub(super) total_timeout: Duration,
    pub(super) user_agent: &'a str,
    pub(super) accept: &'a str,
    pub(super) referer: Option<&'a str>,
    pub(super) check_sensitive_query: bool,
}

impl<'a> RedirectOptions<'a> {
    pub(super) fn html(total_timeout: Duration, user_agent: &'a str) -> Self {
        Self {
            max_redirects: MAX_REDIRECTS,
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
            total_timeout,
            user_agent: SAFARI_USER_AGENT,
            accept: JSON_ACCEPT,
            referer: None,
            check_sensitive_query: false,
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

fn is_tracking_query_key(raw_key: &str) -> bool {
    let lower = raw_key.trim().to_ascii_lowercase();
    lower.starts_with("utm_") || TRACKING_QUERY_KEYS.contains(&lower.as_str())
}

pub(super) fn strip_tracking_query_params(url: &mut Url) {
    let Some(query) = url.query() else {
        return;
    };
    if query.is_empty() {
        return;
    }
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if !pairs.iter().any(|(k, _)| is_tracking_query_key(k)) {
        return;
    }
    let kept: Vec<(String, String)> = pairs
        .into_iter()
        .filter(|(k, _)| !is_tracking_query_key(k))
        .collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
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
    if validate_url_host(&url, policy).is_err() || has_sensitive_query_params(&url) {
        return None;
    }
    strip_tracking_query_params(&mut url);
    Some(url)
}

pub(super) fn has_sensitive_query_params(url: &Url) -> bool {
    let Some(query) = url.query() else {
        return false;
    };
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let raw_key = pair.split_once('=').map_or(pair, |(key, _)| key);
        let key = raw_key.trim().to_ascii_lowercase().replace('-', "_");
        if key.is_empty() {
            continue;
        }
        if SENSITIVE_QUERY_KEYS.contains(&key.as_str())
            || SENSITIVE_QUERY_SUFFIXES
                .iter()
                .any(|suffix| key.ends_with(suffix))
        {
            return true;
        }
    }
    false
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
    if a == 198 && (b & 0xfe) == 18 {
        return false;
    }
    if (a == 198 && b == 51 && c == 100) || (a == 203 && b == 0 && c == 113) {
        return false;
    }
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_public_ipv4(mapped);
    }
    let seg = ip.segments();
    // Deprecated IPv4-compatible addresses ::/96.
    if seg[..6] == [0; 6] {
        return false;
    }
    // Unique local (fc00::/7), link-local (fe80::/10), site-local (fec0::/10).
    if (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80 || (seg[0] & 0xffc0) == 0xfec0 {
        return false;
    }
    // Documentation prefix 2001:db8::/32.
    if seg[0] == 0x2001 && seg[1] == 0x0db8 {
        return false;
    }
    true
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
    explicit_proxy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ClientCacheKey {
    pub(super) proxy: String,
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

pub(super) fn build_client_cache_key(proxy: Option<&str>, policy: &FetchPolicy) -> ClientCacheKey {
    let allow_loopback = policy_allow_loopback(policy);
    let explicit_proxy = proxy.is_some();
    // Always pin SafePublicResolver for direct connections so DNS SSRF validation is enforced.
    let pinned_resolver = allow_loopback || !explicit_proxy;
    ClientCacheKey {
        proxy: if allow_loopback {
            String::new()
        } else {
            proxy.unwrap_or("").to_string()
        },
        pinned_resolver,
        allow_loopback,
    }
}

pub(super) fn http_client(
    proxy: Option<&str>,
    policy: &FetchPolicy,
) -> Result<SafeHttpClient, FetchErrorKind> {
    let pool = http_client_pool();
    let allow_loopback = policy_allow_loopback(policy);
    let explicit_proxy = proxy.is_some();
    let key = build_client_cache_key(proxy, policy);
    let pinned_resolver = key.pinned_resolver;

    #[cfg(test)]
    let bypass_pool = policy.dns_override.is_some() || (allow_loopback && explicit_proxy);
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
                explicit_proxy,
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

    if let Some(proxy_url) = proxy {
        let proxy_cfg = reqwest::Proxy::all(proxy_url)
            .map_err(|_| FetchErrorKind::Transient("proxy_invalid"))?;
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
        let mut guard = nami::lock_or_recover(pool);
        guard.retain(|(cached_key, _)| *cached_key != key);
        if guard.len() >= MAX_CACHED_CLIENTS {
            guard.remove(0);
        }
        guard.push((key, client.clone()));
    }
    Ok(SafeHttpClient {
        inner: client,
        explicit_proxy,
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
    next.set_fragment(None);
    validate_url_host(&next, policy).map_err(FetchErrorKind::Blocked)?;
    if seen_https && next.scheme() == "http" {
        return Err(FetchErrorKind::Blocked("https_downgrade"));
    }
    if check_sensitive_query && has_sensitive_query_params(&next) {
        return Err(FetchErrorKind::Blocked("sensitive_query"));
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
        current.set_fragment(None);
        let mut visited: HashSet<String> = HashSet::with_capacity(opts.max_redirects + 1);
        let mut seen_https = false;

        for hop in 0..=opts.max_redirects {
            validate_url_host(&current, policy).map_err(FetchErrorKind::Blocked)?;
            if opts.check_sensitive_query && has_sensitive_query_params(&current) {
                return Err(FetchErrorKind::Blocked("sensitive_query"));
            }
            if !policy_allow_loopback(policy) && client.explicit_proxy {
                verify_target_host_dns(&current, policy).await?;
            }
            seen_https |= current.scheme() == "https";
            visited.insert(current.as_str().to_string());

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(FetchErrorKind::Transient("timeout"));
            }

            let mut req = client
                .inner
                .get(current.clone())
                .timeout(remaining)
                .header(header::USER_AGENT, opts.user_agent)
                .header(header::ACCEPT, opts.accept)
                .header(header::ACCEPT_LANGUAGE, "en-US,en;q=0.9");
            if hop == 0 {
                if let Some(referer) = opts.referer {
                    req = req.header(header::REFERER, referer);
                }
            }

            let response = req.send().await.map_err(|err| {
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

            if status == StatusCode::OK {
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
