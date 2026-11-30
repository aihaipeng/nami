use crate::{media, platform, AppState};
use reqwest::{header, redirect, Client, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Notify, Semaphore};

const MAX_HTML_BYTES: usize = 512 * 1024;
const MAX_FAVICON_DOWNLOAD_BYTES: usize = 1024 * 1024;
const MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES: usize = 8 * 1024 * 1024;
#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
const MAX_PORTABLE_IMAGE_BYTES: usize = 2 * 1024 * 1024;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
const MAX_DECODED_PIXELS: u64 = 64 * 1024 * 1024;
const FAVICON_TARGET_PIXELS: u32 = 64;
const PREVIEW_IMAGE_MAX_PIXELS: u32 = 960;
const MAX_REDIRECTS: usize = 5;
const FAVICON_REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
const DETAIL_REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const DNS_CHECK_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_CONCURRENT_FAVICONS: usize = 4;
const MAX_FAVICON_QUEUE: usize = 24;
const MAX_MEMORY_STATUS_ENTRIES: usize = 512;
const MAX_PREFETCH_BATCH_HOSTS: usize = 48;
const MAX_TITLE_CHARS: usize = 300;
const MAX_CACHED_CLIENTS: usize = 8;

const META_CACHE_VERSION: u8 = 2;
const META_SOFT_TTL_SECS: u64 = 60 * 60;
const META_HARD_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const NEGATIVE_TTL_SECS: u64 = 15 * 60;

const MAX_META_CACHE_FILES: usize = 512;
const MAX_META_CACHE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FAVICON_CACHE_FILES: usize = 500;
const MAX_FAVICON_CACHE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_IMAGE_CACHE_FILES: usize = 200;
const MAX_IMAGE_CACHE_BYTES: u64 = 24 * 1024 * 1024;

const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.1 Safari/605.1.15";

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FaviconProvider {
    #[default]
    Direct,
    Duckduckgo,
    Google,
    None,
}

impl FaviconProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Duckduckgo => "duckduckgo",
            Self::Google => "google",
            Self::None => "none",
        }
    }

    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("duckduckgo") => Self::Duckduckgo,
            Some("google") => Self::Google,
            Some("none") => Self::None,
            _ => Self::Direct,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkPreviewResult {
    pub title: Option<String>,
    pub image_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FaviconPrefetchResult {
    pub ready: Vec<String>,
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FaviconUpdatedEvent {
    host: String,
    ready: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedMeta {
    #[serde(default)]
    version: u8,
    title: Option<String>,
    has_image: bool,
    failed: bool,
    fetched_at_secs: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaviconMemoryStatus {
    Ready,
    FailedUntil(u64),
}

#[derive(Default)]
struct FaviconQueueState {
    pending: VecDeque<String>,
    queued: HashSet<String>,
    in_flight: HashSet<String>,
    status: HashMap<String, FaviconMemoryStatus>,
    status_order: VecDeque<String>,
    epoch: u64,
}

impl FaviconQueueState {
    fn record_status(&mut self, host: String, value: FaviconMemoryStatus) {
        if !self.status.contains_key(&host) {
            self.status_order.push_back(host.clone());
        }
        self.status.insert(host, value);
        while self.status.len() > MAX_MEMORY_STATUS_ENTRIES {
            if let Some(oldest) = self.status_order.pop_front() {
                self.status.remove(&oldest);
            } else {
                break;
            }
        }
    }
}

pub(crate) struct LinkPreviewRuntime {
    favicon_state: Mutex<FaviconQueueState>,
    favicon_semaphore: Arc<Semaphore>,
    favicon_notify: Arc<Notify>,
    favicon_worker_started: Mutex<bool>,
    detail_generation: AtomicU64,
    detail_cancel: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    detail_refreshing: Mutex<HashSet<String>>,
}

impl Default for LinkPreviewRuntime {
    fn default() -> Self {
        Self {
            favicon_state: Mutex::new(FaviconQueueState::default()),
            favicon_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_FAVICONS)),
            favicon_notify: Arc::new(Notify::new()),
            favicon_worker_started: Mutex::new(false),
            detail_generation: AtomicU64::new(0),
            detail_cancel: Mutex::new(None),
            detail_refreshing: Mutex::new(HashSet::new()),
        }
    }
}

impl LinkPreviewRuntime {
    pub(crate) fn on_clipboard_hidden(&self) {
        self.cancel_detail();
        let mut state = self.favicon_state.lock().unwrap();
        state.pending.clear();
        state.queued.clear();
    }

    pub(crate) fn cancel_detail(&self) {
        self.detail_generation.fetch_add(1, Ordering::SeqCst);
        if let Some(cancel) = self.detail_cancel.lock().unwrap().take() {
            let _ = cancel.send(());
        }
    }

    pub(crate) fn reset_favicon_state(&self, clear_disk_dir: Option<&Path>) {
        {
            let mut state = self.favicon_state.lock().unwrap();
            state.epoch = state.epoch.wrapping_add(1);
            state.pending.clear();
            state.queued.clear();
            state.status.clear();
            state.status_order.clear();
        }
        if let Some(root) = clear_disk_dir {
            clear_dir_files(&root.join("favicons"));
        }
    }

    pub(crate) fn clear_all_caches(&self, root: Option<&Path>) {
        self.cancel_detail();
        {
            let mut state = self.favicon_state.lock().unwrap();
            state.epoch = state.epoch.wrapping_add(1);
            state.pending.clear();
            state.queued.clear();
            state.status.clear();
            state.status_order.clear();
        }
        self.detail_refreshing.lock().unwrap().clear();
        if let Some(root) = root {
            clear_dir_files(&root.join("meta"));
            clear_dir_files(&root.join("images"));
            clear_dir_files(&root.join("favicons"));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedHeadMetadata {
    title: Option<String>,
    image_url: Option<String>,
    favicon_urls: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default)]
struct FetchPolicy {
    #[cfg(test)]
    allow_loopback: bool,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn cache_root(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_cache_dir()
        .ok()
        .map(|root| root.join("link-previews"))
}

fn ensure_private_dir(directory: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn clear_dir_files(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn sha256_hex(prefix: &[u8], value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(value.as_bytes());
    format!("{:x}", hasher.finalize())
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

pub(crate) fn favicon_hash(host: &str) -> Option<String> {
    let canonical = canonical_favicon_host(host)?;
    Some(sha256_hex(b"favicon\0", &canonical))
}

pub(crate) fn is_valid_hex_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub(crate) fn normalize_link_url(raw: &str) -> Option<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 4096 * 4
        || trimmed.encode_utf16().count() > 4096
        || trimmed.contains('\\')
        || trimmed.chars().any(|ch| {
            ch.is_control() || ch.is_whitespace() || matches!(ch, '\u{2028}' | '\u{2029}')
        })
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_scheme = lower.starts_with("http://") || lower.starts_with("https://");
    let has_www = !has_scheme && lower.starts_with("www.");
    if !has_scheme && !has_www {
        return None;
    }
    if has_scheme {
        let after_scheme = trimmed.split_once("://").map_or("", |(_, rest)| rest);
        if after_scheme.starts_with('/') {
            return None;
        }
    }
    let candidate = if has_www {
        format!("https://{trimmed}")
    } else {
        trimmed.to_string()
    };
    let mut url = Url::parse(&candidate).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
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
    // Fragments are never sent over HTTP; strip before hashing or requesting.
    url.set_fragment(None);
    Some(url)
}

pub(crate) fn detail_url_hash_for_text(text: &str) -> Option<String> {
    let url = normalize_link_url(text)?;
    Some(sha256_hex(b"link-meta\0", url.as_str()))
}

fn has_sensitive_query_params(url: &Url) -> bool {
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
    if seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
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

fn is_dns_resolved_ips_allowed(ips: &[IpAddr]) -> bool {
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
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return is_public_ip(ip);
    }
    if lower.starts_with('[') && lower.ends_with(']') {
        return lower[1..lower.len() - 1]
            .parse::<Ipv6Addr>()
            .is_ok_and(is_public_ipv6);
    }
    if !lower.contains('.')
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".arpa")
        || lower.ends_with(".localdomain")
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

fn validate_url_host(url: &Url, policy: FetchPolicy) -> Result<(), &'static str> {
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

async fn verify_dns_public(
    url: &Url,
    has_proxy: bool,
    policy: FetchPolicy,
) -> Result<(), &'static str> {
    validate_url_host(url, policy)?;
    #[cfg(test)]
    if policy.allow_loopback {
        return Ok(());
    }
    let Some(host) = url.host_str() else {
        return Err("missing_host");
    };
    if parse_host_ip(host).is_some() {
        return Ok(());
    }
    let domain = host.to_string();
    let port = url.port_or_known_default().unwrap_or(443);
    let lookup = tokio::time::timeout(
        DNS_CHECK_TIMEOUT,
        tauri::async_runtime::spawn_blocking(move || {
            (domain.as_str(), port)
                .to_socket_addrs()
                .map(|iter| iter.map(|addr| addr.ip()).collect::<Vec<_>>())
        }),
    )
    .await;

    match lookup {
        Ok(Ok(Ok(ips))) if !ips.is_empty() => {
            if is_dns_resolved_ips_allowed(&ips) {
                Ok(())
            } else {
                Err("private_dns_target")
            }
        }
        // When behind a proxy (including macOS system proxy), local DNS may be unavailable for
        // external domains; target hostname was already validated above.
        _ if has_proxy => Ok(()),
        _ => Err("dns_failed"),
    }
}

fn has_system_proxy() -> bool {
    if platform::has_system_proxy() {
        return true;
    }
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        if std::env::var_os(key).is_some_and(|value| !value.is_empty()) {
            return true;
        }
    }
    false
}

fn http_client(proxy: Option<&str>, timeout: Duration) -> Result<Client, &'static str> {
    static CLIENTS: OnceLock<Mutex<Vec<(String, u64, Client)>>> = OnceLock::new();
    let pool = CLIENTS.get_or_init(|| Mutex::new(Vec::new()));
    let key = proxy.unwrap_or("").to_string();
    let secs = timeout.as_secs();
    {
        let mut guard = pool.lock().unwrap();
        if let Some(pos) = guard
            .iter()
            .position(|(cached_key, cached_secs, _)| *cached_key == key && *cached_secs == secs)
        {
            let entry = guard.remove(pos);
            let client = entry.2.clone();
            guard.push(entry);
            return Ok(client);
        }
    }

    let mut builder = Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .redirect(redirect::Policy::none());
    if let Some(proxy_url) = proxy {
        let proxy = reqwest::Proxy::all(proxy_url).map_err(|_| "proxy_invalid")?;
        builder = builder.proxy(proxy);
    }
    let client = builder.build().map_err(|_| "http_client")?;
    {
        let mut guard = pool.lock().unwrap();
        guard.retain(|(cached_key, cached_secs, _)| *cached_key != key || *cached_secs != secs);
        if guard.len() >= MAX_CACHED_CLIENTS {
            guard.remove(0);
        }
        guard.push((key, secs, client.clone()));
    }
    Ok(client)
}

async fn get_following_safe_redirects(
    client: &Client,
    initial_url: Url,
    accept: &str,
    has_proxy: bool,
    policy: FetchPolicy,
) -> Result<(Url, reqwest::Response), &'static str> {
    let mut current = initial_url;
    for _ in 0..=MAX_REDIRECTS {
        verify_dns_public(&current, has_proxy, policy).await?;
        let response = client
            .get(current.clone())
            .header(header::ACCEPT, accept)
            .header(header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
            .send()
            .await
            .map_err(|_| "network_error")?;
        if response.status().is_redirection() {
            let Some(location) = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
            else {
                return Err("redirect_missing_location");
            };
            let next = current.join(location).map_err(|_| "redirect_invalid")?;
            current = next;
            continue;
        }
        if !response.status().is_success() {
            return Err("http_status");
        }
        return Ok((current, response));
    }
    Err("too_many_redirects")
}

async fn read_html_head(mut response: reqwest::Response) -> Result<String, &'static str> {
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !content_type.is_empty()
        && !content_type.contains("text/html")
        && !content_type.contains("application/xhtml+xml")
    {
        return Err("non_html");
    }

    let mut buffer = Vec::with_capacity(16 * 1024);
    while let Some(chunk) = response.chunk().await.map_err(|_| "read_error")? {
        let remaining = MAX_HTML_BYTES.saturating_sub(buffer.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buffer.extend_from_slice(&chunk[..take]);
        if contains_ascii_case_insensitive(&buffer, b"</head>") || buffer.len() >= MAX_HTML_BYTES {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buffer).into_owned())
}

async fn read_bounded_bytes(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, &'static str> {
    if let Some(len) = response.content_length() {
        if len > max_bytes as u64 {
            return Err("response_too_large");
        }
    }
    let mut buffer = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "read_error")? {
        if buffer.len().saturating_add(chunk.len()) > max_bytes {
            return Err("response_too_large");
        }
        buffer.extend_from_slice(&chunk);
    }
    if buffer.is_empty() {
        return Err("empty_body");
    }
    Ok(buffer)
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

fn parse_icon_size(sizes: &str) -> Option<u32> {
    let mut best: Option<u32> = None;
    for token in sizes.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        let Some((w, h)) = lower.split_once('x') else {
            continue;
        };
        let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) else {
            continue;
        };
        if w == 0 || h == 0 {
            continue;
        }
        let dim = w.max(h);
        best = Some(match best {
            Some(prev) if prev.abs_diff(64) <= dim.abs_diff(64) => prev,
            _ => dim,
        });
    }
    best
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

fn parse_html_head(html: &str, base_url: &Url) -> ParsedHeadMetadata {
    let slice = if let Some(end) = find_ascii_case_insensitive(html, "</head>", 0) {
        &html[..end]
    } else {
        html
    };

    let bytes = slice.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let mut og_title: Option<String> = None;
    let mut twitter_title: Option<String> = None;
    let mut doc_title: Option<String> = None;
    let mut og_image: Option<String> = None;
    let mut twitter_image: Option<String> = None;
    let mut scored_favicons: Vec<(i32, String)> = Vec::new();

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
                let closer = format!("</{tag_name}>");
                if let Some(close_pos) = find_ascii_case_insensitive(slice, &closer, i) {
                    i = close_pos + closer.len();
                } else {
                    break;
                }
            }
            "title" => {
                if let Some(close_pos) = find_ascii_case_insensitive(slice, "</title>", i) {
                    if doc_title.is_none() {
                        doc_title = clean_title(&slice[i..close_pos]);
                    }
                    i = close_pos + "</title>".len();
                }
            }
            "meta" => {
                let attrs = parse_tag_attributes(attr_str);
                let mut keys: Vec<String> = Vec::with_capacity(2);
                let mut content: Option<String> = None;
                for (attr_name, attr_val) in attrs {
                    match attr_name.as_str() {
                        "property" | "name" => {
                            let lower = attr_val.to_ascii_lowercase();
                            if !lower.is_empty() && !keys.contains(&lower) {
                                keys.push(lower);
                            }
                        }
                        "content" if content.is_none() && !attr_val.is_empty() => {
                            content = Some(attr_val);
                        }
                        _ => {}
                    }
                }
                if let Some(content) = content {
                    for key in keys {
                        match key.as_str() {
                            "og:title" if og_title.is_none() => {
                                og_title = clean_title(&content);
                            }
                            "twitter:title" if twitter_title.is_none() => {
                                twitter_title = clean_title(&content);
                            }
                            "og:image" | "og:image:secure_url" | "og:image:url"
                                if og_image.is_none() =>
                            {
                                if let Ok(resolved) = base_url.join(content.trim()) {
                                    if matches!(resolved.scheme(), "http" | "https") {
                                        og_image = Some(resolved.into());
                                    }
                                }
                            }
                            "twitter:image" | "twitter:image:src" if twitter_image.is_none() => {
                                if let Ok(resolved) = base_url.join(content.trim()) {
                                    if matches!(resolved.scheme(), "http" | "https") {
                                        twitter_image = Some(resolved.into());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "link" => {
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
                    let score =
                        score_favicon_candidate(&rel, &href, sizes.as_deref(), mime.as_deref());
                    if score > 0 {
                        if let Ok(resolved) = base_url.join(href.trim()) {
                            if matches!(resolved.scheme(), "http" | "https") {
                                scored_favicons.push((score, resolved.into()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    scored_favicons.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut favicon_urls = Vec::new();
    for (_, url) in scored_favicons {
        if !favicon_urls.contains(&url) {
            favicon_urls.push(url);
        }
        if favicon_urls.len() >= 3 {
            break;
        }
    }

    ParsedHeadMetadata {
        title: og_title.or(twitter_title).or(doc_title),
        image_url: og_image.or(twitter_image),
        favicon_urls,
    }
}

pub(crate) fn detect_raster_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() >= 3 && bytes[0] == 0xff && bytes[1] == 0xd8 && bytes[2] == 0xff {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 4 && bytes[0..4] == [0x00, 0x00, 0x01, 0x00] {
        Some("image/x-icon")
    } else {
        None
    }
}

fn normalize_downloaded_image(bytes: &[u8], max_pixels: u32) -> Option<Vec<u8>> {
    if bytes.is_empty() {
        return None;
    }
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    {
        let (width, height) = platform::image_dimensions(bytes).ok()?;
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_DECODED_PIXELS {
            return None;
        }
        platform::clipboard_image_preview(bytes, max_pixels).ok()
    }
    #[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
    {
        let _ = max_pixels;
        if bytes.len() > MAX_PORTABLE_IMAGE_BYTES {
            return None;
        }
        detect_raster_mime(bytes)?;
        Some(bytes.to_vec())
    }
}

fn write_atomic_file(directory: &Path, filename: &str, bytes: &[u8]) -> std::io::Result<()> {
    ensure_private_dir(directory)?;
    let target = directory.join(filename);
    let temp = directory.join(format!(".{filename}.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, bytes)?;
    if std::fs::rename(&temp, &target).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    Ok(())
}

fn read_cached_meta(root: &Path, url_hash: &str) -> Option<CachedMeta> {
    let path = root.join("meta").join(format!("{url_hash}.json"));
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_cached_meta(root: &Path, url_hash: &str, meta: &CachedMeta) {
    if let Ok(bytes) = serde_json::to_vec(meta) {
        let _ = write_atomic_file(&root.join("meta"), &format!("{url_hash}.json"), &bytes);
    }
}

pub(crate) fn read_cached_favicon(
    app: &AppHandle,
    raw_host: &str,
) -> Option<(Vec<u8>, &'static str)> {
    let root = cache_root(app)?;
    let hash = favicon_hash(raw_host)?;
    read_cached_image_file(&root.join("favicons").join(format!("{hash}.png")))
}

pub(crate) fn read_cached_preview_image(
    app: &AppHandle,
    url_hash: &str,
) -> Option<(Vec<u8>, &'static str)> {
    if !is_valid_hex_hash(url_hash) {
        return None;
    }
    let root = cache_root(app)?;
    read_cached_image_file(&root.join("images").join(format!("{url_hash}.png")))
}

fn read_cached_image_file(path: &Path) -> Option<(Vec<u8>, &'static str)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mime = detect_raster_mime(&bytes)?;
    Some((bytes, mime))
}

fn favicon_file_exists(root: &Path, host: &str) -> bool {
    let Some(hash) = favicon_hash(host) else {
        return false;
    };
    let path = root.join("favicons").join(format!("{hash}.png"));
    std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

fn preview_image_file_exists(root: &Path, url_hash: &str) -> bool {
    let path = root.join("images").join(format!("{url_hash}.png"));
    std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

pub(crate) fn remove_detail_cache_for_text(app: &AppHandle, text: &str) {
    let Some(url_hash) = detail_url_hash_for_text(text) else {
        return;
    };
    let Some(root) = cache_root(app) else {
        return;
    };
    let _ = std::fs::remove_file(root.join("meta").join(format!("{url_hash}.json")));
    let _ = std::fs::remove_file(root.join("images").join(format!("{url_hash}.png")));
}

fn prune_bucket(directory: &Path, max_files: usize, max_bytes: u64) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return (0, 0);
    };
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    let mut removed = 0usize;
    let mut removed_bytes = 0u64;

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.ends_with(".tmp") {
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
                removed_bytes = removed_bytes.saturating_add(meta.len());
            }
            continue;
        }
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(meta.len());
        files.push((modified, meta.len(), path));
    }

    if files.len() <= max_files && total_bytes <= max_bytes {
        return (removed, removed_bytes);
    }

    files.sort_by_key(|(modified, _, _)| *modified);
    let mut remaining_files = files.len();
    for (_, size, path) in files {
        if remaining_files <= max_files && total_bytes <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
            removed_bytes = removed_bytes.saturating_add(size);
            remaining_files = remaining_files.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(size);
        }
    }
    (removed, removed_bytes)
}

pub(crate) fn prune_caches_in(root: &Path) -> (usize, u64) {
    let (m_count, m_bytes) = prune_bucket(
        &root.join("meta"),
        MAX_META_CACHE_FILES,
        MAX_META_CACHE_BYTES,
    );
    let (f_count, f_bytes) = prune_bucket(
        &root.join("favicons"),
        MAX_FAVICON_CACHE_FILES,
        MAX_FAVICON_CACHE_BYTES,
    );
    let (i_count, i_bytes) = prune_bucket(
        &root.join("images"),
        MAX_IMAGE_CACHE_FILES,
        MAX_IMAGE_CACHE_BYTES,
    );
    (
        m_count + f_count + i_count,
        m_bytes.saturating_add(f_bytes).saturating_add(i_bytes),
    )
}

pub(crate) fn prune_caches(app: &AppHandle) -> (usize, u64) {
    let Some(root) = cache_root(app) else {
        return (0, 0);
    };
    prune_caches_in(&root)
}

fn app_proxy(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    let prefs = state.translation_preferences.lock().unwrap();
    if !prefs.proxy_enabled {
        return None;
    }
    nami::translation::configured_proxy(&prefs.proxy_url, true)
        .ok()
        .flatten()
        .map(|_| prefs.proxy_url.trim().to_string())
}

async fn fetch_favicon_bytes(
    host: &str,
    provider: FaviconProvider,
    proxy: Option<&str>,
    policy: FetchPolicy,
) -> Option<Vec<u8>> {
    if provider == FaviconProvider::None {
        return None;
    }
    let client = http_client(proxy, FAVICON_REQUEST_TIMEOUT).ok()?;
    let has_proxy = proxy.is_some() || has_system_proxy();

    match provider {
        FaviconProvider::None => None,
        FaviconProvider::Duckduckgo => {
            let url = Url::parse(&format!("https://icons.duckduckgo.com/ip3/{host}.ico")).ok()?;
            fetch_and_normalize_image(
                &client,
                url,
                MAX_FAVICON_DOWNLOAD_BYTES,
                FAVICON_TARGET_PIXELS,
                has_proxy,
                policy,
            )
            .await
        }
        FaviconProvider::Google => {
            let url = Url::parse(&format!(
                "https://www.google.com/s2/favicons?domain={host}&sz=64"
            ))
            .ok()?;
            fetch_and_normalize_image(
                &client,
                url,
                MAX_FAVICON_DOWNLOAD_BYTES,
                FAVICON_TARGET_PIXELS,
                has_proxy,
                policy,
            )
            .await
        }
        FaviconProvider::Direct => fetch_direct_favicon(&client, host, has_proxy, policy).await,
    }
}

async fn fetch_direct_favicon(
    client: &Client,
    host: &str,
    has_proxy: bool,
    policy: FetchPolicy,
) -> Option<Vec<u8>> {
    let origin = Url::parse(&format!("https://{host}/")).ok()?;
    let mut candidates = Vec::new();
    let mut final_origin = origin.clone();

    if let Ok((resolved_url, response)) = get_following_safe_redirects(
        client,
        origin.clone(),
        "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        has_proxy,
        policy,
    )
    .await
    {
        final_origin = resolved_url.clone();
        if let Ok(html) = read_html_head(response).await {
            let parsed = parse_html_head(&html, &resolved_url);
            candidates.extend(parsed.favicon_urls);
        }
    }

    if let Ok(default_ico) = final_origin.join("/favicon.ico") {
        let s: String = default_ico.into();
        if !candidates.contains(&s) {
            candidates.push(s);
        }
    }

    for candidate in candidates.into_iter().take(4) {
        let Ok(url) = Url::parse(&candidate) else {
            continue;
        };
        if let Some(png) = fetch_and_normalize_image(
            client,
            url,
            MAX_FAVICON_DOWNLOAD_BYTES,
            FAVICON_TARGET_PIXELS,
            has_proxy,
            policy,
        )
        .await
        {
            return Some(png);
        }
    }
    None
}

async fn fetch_and_normalize_image(
    client: &Client,
    url: Url,
    max_download_bytes: usize,
    max_pixels: u32,
    has_proxy: bool,
    policy: FetchPolicy,
) -> Option<Vec<u8>> {
    let (_, response) = get_following_safe_redirects(
        client,
        url,
        "image/png,image/webp,image/jpeg,image/gif,image/x-icon,image/*;q=0.8,*/*;q=0.5",
        has_proxy,
        policy,
    )
    .await
    .ok()?;
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("svg") || content_type.contains("text/html") {
        return None;
    }
    let raw = read_bounded_bytes(response, max_download_bytes)
        .await
        .ok()?;
    tauri::async_runtime::spawn_blocking(move || normalize_downloaded_image(&raw, max_pixels))
        .await
        .ok()
        .flatten()
}

fn ensure_favicon_worker(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut started = state.link_preview.favicon_worker_started.lock().unwrap();
    if *started {
        return;
    }
    *started = true;
    drop(started);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let notify = app.state::<AppState>().link_preview.favicon_notify.clone();
        let semaphore = app
            .state::<AppState>()
            .link_preview
            .favicon_semaphore
            .clone();
        loop {
            let next_job = {
                let state = app.state::<AppState>();
                let mut queue = state.link_preview.favicon_state.lock().unwrap();
                let popped = queue.pending.pop_back();
                if let Some(host) = popped {
                    queue.queued.remove(&host);
                    queue.in_flight.insert(host.clone());
                    Some((host, queue.epoch))
                } else {
                    None
                }
            };
            let Some((host, epoch)) = next_job else {
                notify.notified().await;
                continue;
            };

            let Ok(permit) = semaphore.clone().acquire_owned().await else {
                break;
            };
            let task_app = app.clone();
            tauri::async_runtime::spawn(async move {
                let _permit = permit;
                let (enabled, provider) = {
                    let state = task_app.state::<AppState>();
                    let options = state.clipboard_options.lock().unwrap();
                    (options.link_preview_enabled, options.favicon_provider)
                };
                if !enabled || provider == FaviconProvider::None {
                    let state = task_app.state::<AppState>();
                    state
                        .link_preview
                        .favicon_state
                        .lock()
                        .unwrap()
                        .in_flight
                        .remove(&host);
                    return;
                }

                let proxy = app_proxy(&task_app);
                let result =
                    fetch_favicon_bytes(&host, provider, proxy.as_deref(), FetchPolicy::default())
                        .await;

                let mut saved = false;
                if let (Some(bytes), Some(root), Some(hash)) =
                    (result, cache_root(&task_app), favicon_hash(&host))
                {
                    let dir = root.join("favicons");
                    let filename = format!("{hash}.png");
                    let written = tauri::async_runtime::spawn_blocking(move || {
                        write_atomic_file(&dir, &filename, &bytes).is_ok()
                    })
                    .await
                    .unwrap_or(false);
                    saved = written;
                }

                let should_emit = {
                    let state = task_app.state::<AppState>();
                    let mut queue = state.link_preview.favicon_state.lock().unwrap();
                    queue.in_flight.remove(&host);
                    if queue.epoch == epoch {
                        let status = if saved {
                            FaviconMemoryStatus::Ready
                        } else {
                            FaviconMemoryStatus::FailedUntil(
                                now_secs().saturating_add(NEGATIVE_TTL_SECS),
                            )
                        };
                        queue.record_status(host.clone(), status);
                        true
                    } else {
                        false
                    }
                };

                if should_emit {
                    if let Some(view) = task_app
                        .get_webview("clipboard")
                        .or_else(|| task_app.get_webview("translation"))
                    {
                        let _ = view.emit(
                            "clipboard_favicon_updated",
                            FaviconUpdatedEvent { host, ready: saved },
                        );
                    }
                }
            });
        }
    });
}

pub(crate) fn prefetch_favicons(app: &AppHandle, raw_hosts: Vec<String>) -> FaviconPrefetchResult {
    let state = app.state::<AppState>();
    let (enabled, provider) = {
        let options = state.clipboard_options.lock().unwrap();
        (options.link_preview_enabled, options.favicon_provider)
    };
    if !enabled || provider == FaviconProvider::None {
        return FaviconPrefetchResult::default();
    }

    let root = cache_root(app);
    let now = now_secs();
    let mut ready = Vec::new();
    let mut missing = Vec::new();
    let mut to_enqueue = Vec::new();
    let mut seen = HashSet::new();

    for raw in raw_hosts.into_iter().take(MAX_PREFETCH_BATCH_HOSTS) {
        let Some(host) = canonical_favicon_host(&raw) else {
            continue;
        };
        if !seen.insert(host.clone()) {
            continue;
        }
        let cached_status = state
            .link_preview
            .favicon_state
            .lock()
            .unwrap()
            .status
            .get(&host)
            .copied();
        match cached_status {
            Some(FaviconMemoryStatus::Ready) => {
                if root.as_ref().is_some_and(|r| favicon_file_exists(r, &host)) {
                    ready.push(host);
                    continue;
                }
            }
            Some(FaviconMemoryStatus::FailedUntil(until)) if now < until => {
                missing.push(host);
                continue;
            }
            _ => {}
        }

        if root.as_ref().is_some_and(|r| favicon_file_exists(r, &host)) {
            state
                .link_preview
                .favicon_state
                .lock()
                .unwrap()
                .record_status(host.clone(), FaviconMemoryStatus::Ready);
            ready.push(host);
            continue;
        }
        to_enqueue.push(host);
    }

    if !to_enqueue.is_empty() {
        ensure_favicon_worker(app);
        let mut queue = state.link_preview.favicon_state.lock().unwrap();
        for host in to_enqueue {
            if queue.in_flight.contains(&host) {
                continue;
            }
            if queue.queued.contains(&host) {
                // Promote to most-recent (LIFO) so currently visible viewport hosts run first.
                queue.pending.retain(|item| item != &host);
                queue.pending.push_back(host);
                continue;
            }
            while queue.pending.len() >= MAX_FAVICON_QUEUE {
                if let Some(evicted) = queue.pending.pop_front() {
                    queue.queued.remove(&evicted);
                } else {
                    break;
                }
            }
            queue.queued.insert(host.clone());
            queue.pending.push_back(host);
        }
        drop(queue);
        state.link_preview.favicon_notify.notify_waiters();
    }

    FaviconPrefetchResult { ready, missing }
}

async fn fetch_detail_metadata_and_image(
    url: Url,
    url_hash: String,
    root: PathBuf,
    proxy: Option<String>,
    policy: FetchPolicy,
) -> CachedMeta {
    let fetched_at_secs = now_secs();
    let persist_meta = |root: PathBuf, url_hash: String, meta: CachedMeta| async move {
        let meta_clone = meta.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            write_cached_meta(&root, &url_hash, &meta_clone);
        })
        .await;
        meta
    };
    let failed_meta = || CachedMeta {
        version: META_CACHE_VERSION,
        title: None,
        has_image: false,
        failed: true,
        fetched_at_secs,
    };

    let Ok(client) = http_client(proxy.as_deref(), DETAIL_REQUEST_TIMEOUT) else {
        return persist_meta(root, url_hash, failed_meta()).await;
    };
    let has_proxy = proxy.is_some() || has_system_proxy();
    let Ok((resolved_url, response)) = get_following_safe_redirects(
        &client,
        url,
        "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        has_proxy,
        policy,
    )
    .await
    else {
        return persist_meta(root, url_hash, failed_meta()).await;
    };

    let Ok(html) = read_html_head(response).await else {
        return persist_meta(root, url_hash, failed_meta()).await;
    };
    let parsed = parse_html_head(&html, &resolved_url);
    let mut has_image = false;

    if let Some(image_str) = parsed.image_url {
        if let Ok(image_url) = Url::parse(&image_str) {
            if let Some(png_bytes) = fetch_and_normalize_image(
                &client,
                image_url,
                MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES,
                PREVIEW_IMAGE_MAX_PIXELS,
                has_proxy,
                policy,
            )
            .await
            {
                let dir = root.join("images");
                let filename = format!("{url_hash}.png");
                has_image = tauri::async_runtime::spawn_blocking(move || {
                    write_atomic_file(&dir, &filename, &png_bytes).is_ok()
                })
                .await
                .unwrap_or(false);
            }
        }
    }

    let failed = parsed.title.is_none() && !has_image;
    let meta = CachedMeta {
        version: META_CACHE_VERSION,
        title: parsed.title,
        has_image,
        failed,
        fetched_at_secs,
    };
    persist_meta(root, url_hash, meta).await
}

fn should_serve_negative_cache(meta: &CachedMeta, now: u64) -> bool {
    meta.failed
        && meta.version >= META_CACHE_VERSION
        && now.saturating_sub(meta.fetched_at_secs) < NEGATIVE_TTL_SECS
}

fn meta_to_result(meta: &CachedMeta, url_hash: &str, root: &Path) -> LinkPreviewResult {
    let image_url = if meta.has_image && preview_image_file_exists(root, url_hash) {
        Some(media::media_url(&format!(
            "/link-preview/{url_hash}?v={}",
            meta.fetched_at_secs
        )))
    } else {
        None
    };
    LinkPreviewResult {
        title: meta.title.clone(),
        image_url,
    }
}

pub(crate) async fn load_detail_preview(app: &AppHandle, raw_text: &str) -> LinkPreviewResult {
    let state = app.state::<AppState>();
    let enabled = state.clipboard_options.lock().unwrap().link_preview_enabled;
    if !enabled {
        return LinkPreviewResult::default();
    }
    let Some(url) = normalize_link_url(raw_text) else {
        return LinkPreviewResult::default();
    };
    if validate_url_host(&url, FetchPolicy::default()).is_err() || has_sensitive_query_params(&url)
    {
        return LinkPreviewResult::default();
    }
    let Some(root) = cache_root(app) else {
        return LinkPreviewResult::default();
    };
    let url_hash = sha256_hex(b"link-meta\0", url.as_str());
    let now = now_secs();

    let root_for_read = root.clone();
    let hash_for_read = url_hash.clone();
    let cached = tauri::async_runtime::spawn_blocking(move || {
        read_cached_meta(&root_for_read, &hash_for_read)
    })
    .await
    .ok()
    .flatten();

    if let Some(meta) = cached {
        let age = now.saturating_sub(meta.fetched_at_secs);
        if meta.failed {
            if should_serve_negative_cache(&meta, now) {
                return LinkPreviewResult::default();
            }
        } else if age < META_SOFT_TTL_SECS {
            return meta_to_result(&meta, &url_hash, &root);
        } else if age < META_HARD_TTL_SECS {
            let result = meta_to_result(&meta, &url_hash, &root);
            // Soft-stale: serve cached immediately and refresh quietly in background once.
            let should_refresh = state
                .link_preview
                .detail_refreshing
                .lock()
                .unwrap()
                .insert(url_hash.clone());
            if should_refresh {
                let bg_app = app.clone();
                let bg_url = url.clone();
                let bg_hash = url_hash.clone();
                let bg_root = root.clone();
                let proxy = app_proxy(app);
                tauri::async_runtime::spawn(async move {
                    let _ = fetch_detail_metadata_and_image(
                        bg_url,
                        bg_hash.clone(),
                        bg_root,
                        proxy,
                        FetchPolicy::default(),
                    )
                    .await;
                    bg_app
                        .state::<AppState>()
                        .link_preview
                        .detail_refreshing
                        .lock()
                        .unwrap()
                        .remove(&bg_hash);
                });
            }
            return result;
        }
    }

    // Single-channel detail fetch: cancel any previous in-flight detail fetch.
    let generation = state
        .link_preview
        .detail_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    if let Some(previous) = state
        .link_preview
        .detail_cancel
        .lock()
        .unwrap()
        .replace(cancel_tx)
    {
        let _ = previous.send(());
    }
    let proxy = app_proxy(app);
    let task_root = root.clone();
    let task_hash = url_hash.clone();
    let outcome = tokio::select! {
        _ = cancel_rx => None,
        meta = fetch_detail_metadata_and_image(
            url,
            task_hash,
            task_root,
            proxy,
            FetchPolicy::default(),
        ) => Some(meta),
    };
    if state.link_preview.detail_generation.load(Ordering::SeqCst) != generation {
        return LinkPreviewResult::default();
    }
    state.link_preview.detail_cancel.lock().unwrap().take();

    match outcome {
        Some(meta) => meta_to_result(&meta, &url_hash, &root),
        None => LinkPreviewResult::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn tiny_png() -> &'static [u8] {
        include_bytes!("../icons/icon.png")
    }

    #[test]
    fn validates_public_ips_and_blocks_private_or_local_hosts() {
        for blocked in [
            "http://localhost:3000/admin",
            "http://127.0.0.1:8080/secret",
            "http://[::1]:8080/",
            "http://10.0.0.1/",
            "http://172.16.0.1/",
            "http://192.168.1.1/router",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
            "http://printer.local/",
            "http://intranet/path",
            "https://user:pass@example.com/private",
            "ftp://example.com/file",
        ] {
            if let Ok(url) = Url::parse(blocked) {
                assert!(
                    validate_url_host(&url, FetchPolicy::default()).is_err(),
                    "expected {blocked} to be rejected"
                );
            }
        }

        for allowed in [
            "https://github.com/sandhiveio/How-Could-I-Be-Hacked",
            "https://x.com/CatGodSandHive/status/123",
            "https://8.8.8.8/",
            "http://wallhaven.cc/w/y86myg",
        ] {
            let url = Url::parse(allowed).unwrap();
            assert!(
                validate_url_host(&url, FetchPolicy::default()).is_ok(),
                "expected {allowed} to be allowed"
            );
        }

        assert!(!is_public_ip(IpAddr::V6(
            "::ffff:127.0.0.1".parse().unwrap()
        )));
        assert!(!is_public_ip(IpAddr::V6(
            "::ffff:192.168.1.5".parse().unwrap()
        )));
        assert!(!is_public_ip(IpAddr::V6("fc00::1".parse().unwrap())));
        assert!(!is_public_ip(IpAddr::V6("fe80::1".parse().unwrap())));
        assert!(is_public_ip(IpAddr::V6(
            "2606:4700:4700::1111".parse().unwrap()
        )));
    }

    #[test]
    fn filters_sensitive_query_params_and_normalizes_urls() {
        let safe = normalize_link_url("https://example.com/post?utm_source=x&id=42#top").unwrap();
        assert_eq!(safe.as_str(), "https://example.com/post?utm_source=x&id=42");
        assert!(!has_sensitive_query_params(&safe));

        for sensitive in [
            "https://example.com/login?token=abc123",
            "https://example.com/oauth?code=xyz",
            "https://example.com/file?X-Amz-Signature=deadbeef",
            "https://example.com/api?api-key=secret",
            "https://example.com/reset?reset_token=123",
        ] {
            let url = normalize_link_url(sensitive).unwrap();
            assert!(
                has_sensitive_query_params(&url),
                "expected {sensitive} to be flagged as sensitive"
            );
        }

        assert!(normalize_link_url("https://user:pass@example.com").is_none());
        assert_eq!(
            canonical_favicon_host("Youtu.Be."),
            Some("youtube.com".to_string())
        );
        assert_eq!(canonical_favicon_host("localhost"), None);
        assert_eq!(canonical_favicon_host("192.168.1.1"), None);
    }

    #[test]
    fn parses_html_head_priority_and_skips_scripts_comments_and_svg_icons() {
        let base = Url::parse("https://example.com/dir/page").unwrap();
        let html = r#"
            <!doctype html>
            <html>
              <head>
                <!-- <meta property="og:title" content="Ignored Comment"> -->
                <script>var x = '<meta property="og:image" content="/bad.png">';</script>
                <title>Fallback &amp; Title</title>
                <meta name="twitter:title" content="Twitter Title" />
                <meta property="og:title" content="OG &quot;Primary&quot; Title" />
                <meta property="og:image" content="/cards/preview.png" />
                <link rel="icon" type="image/svg+xml" href="/icon.svg" />
                <link rel="apple-touch-icon" sizes="180x180" href="/apple-180.png" />
                <link rel="icon" type="image/png" sizes="64x64" href="../icons/fav-64.png" />
                <link rel="shortcut icon" href="/favicon.ico" />
              </head>
              <body>
                <meta property="og:title" content="Body Ignored" />
              </body>
            </html>
        "#;
        let parsed = parse_html_head(html, &base);
        assert_eq!(parsed.title.as_deref(), Some("OG \"Primary\" Title"));
        assert_eq!(
            parsed.image_url.as_deref(),
            Some("https://example.com/cards/preview.png")
        );
        assert_eq!(
            parsed.favicon_urls.first().map(String::as_str),
            Some("https://example.com/icons/fav-64.png")
        );
        assert!(!parsed.favicon_urls.iter().any(|u| u.ends_with(".svg")));
    }

    #[test]
    fn prunes_cache_buckets_by_lru_and_cleans_tmp_files() {
        let base =
            std::env::temp_dir().join(format!("nami-link-preview-prune-{}", uuid::Uuid::new_v4()));
        let images = base.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join(".stale.tmp"), b"tmp").unwrap();
        for idx in 0..5 {
            std::fs::write(images.join(format!("{idx:064x}.png")), tiny_png()).unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        let (removed, _) = prune_bucket(&images, 2, MAX_IMAGE_CACHE_BYTES);
        assert_eq!(removed, 4); // 1 tmp + 3 oldest files
        assert_eq!(std::fs::read_dir(&images).unwrap().count(), 2);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn fetches_html_and_downsamples_og_image_from_local_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_png = tiny_png().to_vec();

        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req = [0u8; 2048];
                let n = stream.read(&mut req).unwrap_or(0);
                let text = String::from_utf8_lossy(&req[..n]);
                let path = text
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                if path == "/card.png" || path == "/direct.png" {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_png.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&server_png);
                } else {
                    let body = r#"<html><head><meta property="og:title" content="Mock Card Title"><meta property="og:image" content="/card.png"></head><body>ok</body></html>"#;
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                }
            }
        });

        let root =
            std::env::temp_dir().join(format!("nami-link-preview-mock-{}", uuid::Uuid::new_v4()));
        let url = Url::parse(&format!("http://127.0.0.1:{}/post", addr.port())).unwrap();
        let url_hash = sha256_hex(b"link-meta\0", url.as_str());
        let direct_img =
            Url::parse(&format!("http://127.0.0.1:{}/direct.png", addr.port())).unwrap();
        let direct_hash = sha256_hex(b"link-meta\0", direct_img.as_str());

        let (meta, non_html_meta) = tauri::async_runtime::block_on(async {
            let meta = fetch_detail_metadata_and_image(
                url,
                url_hash.clone(),
                root.clone(),
                None,
                FetchPolicy {
                    allow_loopback: true,
                },
            )
            .await;
            let non_html = fetch_detail_metadata_and_image(
                direct_img,
                direct_hash.clone(),
                root.clone(),
                None,
                FetchPolicy {
                    allow_loopback: true,
                },
            )
            .await;
            (meta, non_html)
        });
        server.join().unwrap();

        assert!(!meta.failed);
        assert_eq!(meta.title.as_deref(), Some("Mock Card Title"));
        assert!(meta.has_image);
        assert!(preview_image_file_exists(&root, &url_hash));
        assert!(read_cached_meta(&root, &url_hash).is_some());

        // Direct image URLs are non-HTML and must fail cleanly into negative cache.
        assert!(non_html_meta.failed);
        assert!(!non_html_meta.has_image);
        assert!(read_cached_meta(&root, &direct_hash).is_some_and(|cached| cached.failed));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn blocks_redirects_to_non_loopback_private_targets() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let _ = stream.read(&mut req);
            let resp = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes());
        });

        let client = http_client(None, Duration::from_secs(3)).unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{}/redirect", addr.port())).unwrap();
        let err = tauri::async_runtime::block_on(get_following_safe_redirects(
            &client,
            url,
            "text/html",
            false,
            FetchPolicy {
                allow_loopback: true,
            },
        ))
        .unwrap_err();
        server.join().unwrap();
        assert_eq!(err, "test_loopback_only");
    }

    #[test]
    fn allows_tun_fake_ip_dns_for_public_domains_while_blocking_private_targets() {
        // Literal Fake-IP URLs remain rejected at URL validation time.
        let literal_fake_ip = Url::parse("https://198.18.0.75/repo").unwrap();
        assert!(validate_url_host(&literal_fake_ip, FetchPolicy::default()).is_err());

        // Validated public domains resolving via TUN Fake-IP (198.18.0.0/15, optional fc00::/18)
        // must pass DNS checks.
        assert!(is_dns_resolved_ips_allowed(&[IpAddr::V4(Ipv4Addr::new(
            198, 18, 0, 75
        ))]));
        assert!(is_dns_resolved_ips_allowed(&[IpAddr::V4(Ipv4Addr::new(
            198, 19, 255, 1
        ))]));
        assert!(is_dns_resolved_ips_allowed(&[
            IpAddr::V4(Ipv4Addr::new(198, 18, 0, 75)),
            IpAddr::V6("fc00::1234".parse().unwrap()),
        ]));

        // Private LAN, loopback, metadata, CGNAT, and standalone ULA IPv6 remain blocked.
        for blocked in [
            vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))],
            vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))],
            vec![IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1))],
            vec![IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))],
            vec![IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))],
            vec![IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))],
            vec![IpAddr::V6("::1".parse().unwrap())],
            vec![IpAddr::V6("fe80::1".parse().unwrap())],
            vec![IpAddr::V6("fd00::1".parse().unwrap())],
            vec![IpAddr::V6("fc00::1".parse().unwrap())],
            vec![
                IpAddr::V4(Ipv4Addr::new(198, 18, 0, 75)),
                IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
            ],
            vec![
                IpAddr::V4(Ipv4Addr::new(198, 18, 0, 75)),
                IpAddr::V6("fd00::1".parse().unwrap()),
            ],
        ] {
            assert!(
                !is_dns_resolved_ips_allowed(&blocked),
                "expected DNS target {blocked:?} to be rejected"
            );
        }
    }

    #[test]
    fn parses_meta_with_both_name_and_property_and_ignores_stale_v1_negative_cache() {
        let base = Url::parse("https://github.com/example/repo").unwrap();
        let html = r#"<html><head>
            <meta name="image" property="og:image" content="https://opengraph.githubassets.com/card.png" />
            <meta name="title" property="og:title" content="Example Repo" />
        </head></html>"#;
        let parsed = parse_html_head(html, &base);
        assert_eq!(parsed.title.as_deref(), Some("Example Repo"));
        assert_eq!(
            parsed.image_url.as_deref(),
            Some("https://opengraph.githubassets.com/card.png")
        );

        let now = now_secs();
        let legacy_failed: CachedMeta = serde_json::from_str(&format!(
            r#"{{"title":null,"hasImage":false,"failed":true,"fetchedAtSecs":{now}}}"#
        ))
        .unwrap();
        assert_eq!(legacy_failed.version, 0);
        assert!(!should_serve_negative_cache(&legacy_failed, now));

        let current_failed = CachedMeta {
            version: META_CACHE_VERSION,
            title: None,
            has_image: false,
            failed: true,
            fetched_at_secs: now,
        };
        assert!(should_serve_negative_cache(&current_failed, now));
        assert!(!should_serve_negative_cache(
            &current_failed,
            now.saturating_add(NEGATIVE_TTL_SECS)
        ));
    }
}
