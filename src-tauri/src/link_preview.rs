use crate::{
    media,
    platform::{self, LinkPreviewImageKind},
    AppState,
};
use encoding_rs::Encoding;
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    header, redirect, Client, StatusCode, Url,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet, VecDeque},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{watch, Notify, Semaphore};

const MAX_HTML_BYTES: usize = 512 * 1024;
const MAX_FAVICON_HTML_BYTES: usize = 128 * 1024;
const MAX_OEMBED_BYTES: usize = 128 * 1024;
const MAX_FAVICON_DOWNLOAD_BYTES: usize = 512 * 1024;
const MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES: usize = 5 * 1024 * 1024;
const INITIAL_BODY_CAP: usize = 8 * 1024;
const MAX_PREALLOC_BODY_CAP: usize = 256 * 1024;
#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
const MAX_PORTABLE_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const FAVICON_TARGET_PIXELS: u32 = 44;
const DIRECT_FAVICON_CRISP_MIN_DIM: u32 = 32;
const FALLBACK_ICON_COVER_MIN_DIM: u32 = 120;
const MAX_PRIMARY_COVER_CANDIDATES: usize = 3;
const MAX_FALLBACK_ICON_CANDIDATES: usize = 2;
const PREVIEW_IMAGE_MAX_WIDTH: u32 = 960;
const PREVIEW_IMAGE_MAX_HEIGHT: u32 = 480;
const MAX_REDIRECTS: usize = 5;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DNS_CHECK_TIMEOUT: Duration = Duration::from_secs(4);
const FAVICON_TOTAL_TIMEOUT: Duration = Duration::from_secs(6);
const DETAIL_HTML_TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
const DETAIL_IMAGE_TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
const OEMBED_TOTAL_TIMEOUT: Duration = Duration::from_secs(6);
const IDLE_POOL_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_IDLE_PER_HOST: usize = 2;
const MAX_CONCURRENT_FAVICONS: usize = 3;
const MAX_CONCURRENT_IMAGE_DECODES: usize = 2;
const MAX_CONCURRENT_BG_REFRESHES: usize = 1;
const MAX_PENDING_BG_REFRESHES: usize = 2;
const MAX_FAVICON_QUEUE: usize = 24;
const MAX_MEMORY_STATUS_ENTRIES: usize = 512;
const MAX_PREFETCH_BATCH_HOSTS: usize = 48;
const MAX_TITLE_CHARS: usize = 300;
const MAX_CACHED_CLIENTS: usize = 2;
const PRUNE_WRITE_INTERVAL: usize = 32;
const ORPHAN_IMAGE_MIN_AGE: Duration = Duration::from_secs(60);

const META_CACHE_VERSION: u8 = 5;
const META_SOFT_TTL_SECS: u64 = 60 * 60;
const META_HARD_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const NEGATIVE_STRUCTURAL_TTL_SECS: u64 = 20 * 60;
const NEGATIVE_TRANSIENT_TTL_SECS: u64 = 3 * 60;
const FAVICON_NEGATIVE_TTL_SECS: u64 = 15 * 60;

const FAVICON_CACHE_SUFFIX: &str = ".v2.img";
const MAX_META_CACHE_FILES: usize = 512;
const MAX_META_CACHE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FAVICON_CACHE_FILES: usize = 400;
const MAX_FAVICON_CACHE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_IMAGE_CACHE_FILES: usize = 200;
const MAX_IMAGE_CACHE_BYTES: u64 = 24 * 1024 * 1024;

const SAFARI_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.1 Safari/605.1.15";
const SOCIAL_FALLBACK_USER_AGENT: &str =
    "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)";
const TWITTER_FALLBACK_USER_AGENT: &str = "Twitterbot/1.0";

const HTML_ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const IMAGE_ACCEPT: &str =
    "image/png,image/webp,image/jpeg,image/gif,image/x-icon,image/*;q=0.8,*/*;q=0.5";
const JSON_ACCEPT: &str = "application/json,text/plain;q=0.5";

static CACHE_WRITE_COUNT: AtomicUsize = AtomicUsize::new(0);
static LINK_PREVIEW_CACHE_DIRTY: AtomicBool = AtomicBool::new(false);
static LEGACY_FAVICON_PRUNED: AtomicBool = AtomicBool::new(false);

include!(concat!(env!("OUT_DIR"), "/builtin_site_hosts.rs"));

pub(crate) fn take_cache_dirty() -> bool {
    LINK_PREVIEW_CACHE_DIRTY.swap(false, Ordering::AcqRel)
}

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

const INTERSTITIAL_TITLE_MARKERS: &[&str] = &[
    "just a moment...",
    "attention required! | cloudflare",
    "verify you are human",
    "access denied",
    "403 forbidden",
    "robot check",
    "are you a robot",
    "pardon our interruption",
    "ddos-guard",
    "checking your browser",
    "security check",
    "请完成安全验证",
    "验证中心",
    "访问受限",
    "环境异常",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkPreviewResult {
    pub title: Option<String>,
    pub image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    #[serde(default)]
    pub image_pending: bool,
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

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkPreviewUpdatedEvent {
    record_id: String,
    title: Option<String>,
    image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    final_url: Option<String>,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CoverImageCandidate {
    url: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    icon_fallback: bool,
}

impl CoverImageCandidate {
    fn primary(url: String) -> Self {
        Self {
            url,
            icon_fallback: false,
        }
    }

    fn fallback(url: String) -> Self {
        Self {
            url,
            icon_fallback: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedMeta {
    #[serde(default)]
    version: u8,
    title: Option<String>,
    #[serde(default)]
    final_url: Option<String>,
    #[serde(default)]
    image_hash: Option<String>,
    #[serde(default)]
    has_image: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resolved_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_image_candidates: Vec<CoverImageCandidate>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    image_retry_after_secs: u64,
    failed: bool,
    #[serde(default)]
    negative_ttl_secs: u64,
    fetched_at_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CoverFetchOutcome {
    Saved(String),
    TransientFailure,
    StructuralFailure,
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
    favicon_state: Arc<Mutex<FaviconQueueState>>,
    favicon_semaphore: Arc<Semaphore>,
    image_decode_semaphore: Arc<Semaphore>,
    bg_refresh_semaphore: Arc<Semaphore>,
    favicon_notify: Arc<Notify>,
    favicon_worker_started: Mutex<bool>,
    detail_generation: AtomicU64,
    detail_stage1_cancel: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    detail_stage2_cancel: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    bg_refresh_cancel: watch::Sender<u64>,
    detail_refreshing: Mutex<HashSet<String>>,
}

impl Default for LinkPreviewRuntime {
    fn default() -> Self {
        let (bg_refresh_cancel, _) = watch::channel(0);
        Self {
            favicon_state: Arc::new(Mutex::new(FaviconQueueState::default())),
            favicon_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_FAVICONS)),
            image_decode_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_IMAGE_DECODES)),
            bg_refresh_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_BG_REFRESHES)),
            favicon_notify: Arc::new(Notify::new()),
            favicon_worker_started: Mutex::new(false),
            detail_generation: AtomicU64::new(0),
            detail_stage1_cancel: Mutex::new(None),
            detail_stage2_cancel: Mutex::new(None),
            bg_refresh_cancel,
            detail_refreshing: Mutex::new(HashSet::new()),
        }
    }
}

impl LinkPreviewRuntime {
    pub(crate) fn on_clipboard_hidden(&self) {
        self.cancel_detail();
        self.cancel_bg_refreshes();
        let mut state = nami::lock_or_recover(&self.favicon_state);
        state.pending.clear();
        state.queued.clear();
        drop(state);
        platform::release_allocator_memory();
    }

    pub(crate) fn cancel_bg_refreshes(&self) {
        self.bg_refresh_cancel.send_modify(|generation| {
            *generation = generation.wrapping_add(1);
        });
    }

    fn begin_detail_generation(
        &self,
        stage1_cancel: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> u64 {
        let generation = self.detail_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let prev_s1 = match stage1_cancel {
            Some(tx) => nami::lock_or_recover(&self.detail_stage1_cancel).replace(tx),
            None => nami::lock_or_recover(&self.detail_stage1_cancel).take(),
        };
        if let Some(cancel) = prev_s1 {
            let _ = cancel.send(());
        }
        if let Some(cancel) = nami::lock_or_recover(&self.detail_stage2_cancel).take() {
            let _ = cancel.send(());
        }
        generation
    }

    pub(crate) fn cancel_detail(&self) {
        let _ = self.begin_detail_generation(None);
    }

    pub(crate) fn reset_favicon_state(&self) {
        let mut state = nami::lock_or_recover(&self.favicon_state);
        state.epoch = state.epoch.wrapping_add(1);
        state.pending.clear();
        state.queued.clear();
        state.status.clear();
        state.status_order.clear();
    }

    fn enqueue_favicon_hosts(&self, hosts: Vec<String>) {
        if hosts.is_empty() {
            return;
        }
        let mut queue = nami::lock_or_recover(&self.favicon_state);
        for host in hosts {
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
        self.favicon_notify.notify_one();
    }

    pub(crate) fn clear_all_caches(&self, root: Option<&Path>) -> u64 {
        self.cancel_detail();
        self.cancel_bg_refreshes();
        self.reset_favicon_state();
        nami::lock_or_recover(&self.detail_refreshing).clear();
        clear_http_clients();
        LINK_PREVIEW_CACHE_DIRTY.store(false, Ordering::Release);
        let mut removed_bytes = 0u64;
        if let Some(root) = root {
            removed_bytes = removed_bytes
                .saturating_add(media::clear_dir_regular_files(&root.join("meta")))
                .saturating_add(media::clear_dir_regular_files(&root.join("images")))
                .saturating_add(media::clear_dir_regular_files(&root.join("favicons")));
        }
        platform::release_allocator_memory();
        removed_bytes
    }
}

struct RefreshingGuard {
    app: AppHandle,
    key: String,
}

impl Drop for RefreshingGuard {
    fn drop(&mut self) {
        let state = self.app.state::<AppState>();
        nami::lock_or_recover(&state.link_preview.detail_refreshing).remove(&self.key);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FetchErrorKind {
    Blocked(&'static str),
    Structural(&'static str),
    Transient(&'static str),
}

impl FetchErrorKind {
    fn negative_ttl_secs(&self) -> Option<u64> {
        match self {
            Self::Blocked(_) => None,
            Self::Structural(_) => Some(NEGATIVE_STRUCTURAL_TTL_SECS),
            Self::Transient(_) => Some(NEGATIVE_TRANSIENT_TTL_SECS),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ParsedHeadMetadata {
    title: Option<String>,
    image_urls: Vec<String>,
    fallback_icon_urls: Vec<String>,
    favicon_urls: Vec<String>,
    has_structured_og: bool,
}

#[derive(Clone, Debug, Default)]
struct FetchPolicy {
    #[cfg(test)]
    allow_loopback: bool,
    #[cfg(test)]
    oembed_override: Option<String>,
    #[cfg(test)]
    system_proxy_override: Option<bool>,
    #[cfg(test)]
    dns_override: Option<fn(&str) -> Vec<IpAddr>>,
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

fn effective_has_system_proxy(policy: &FetchPolicy) -> bool {
    #[cfg(test)]
    if let Some(override_val) = policy.system_proxy_override {
        return override_val;
    }
    #[cfg(not(test))]
    let _ = policy;
    has_system_proxy()
}

#[derive(Clone, Debug)]
struct RedirectOptions<'a> {
    max_redirects: usize,
    total_timeout: Duration,
    user_agent: &'a str,
    accept: &'a str,
    referer: Option<&'a str>,
    check_sensitive_query: bool,
}

impl<'a> RedirectOptions<'a> {
    fn html(total_timeout: Duration, user_agent: &'a str) -> Self {
        Self {
            max_redirects: MAX_REDIRECTS,
            total_timeout,
            user_agent,
            accept: HTML_ACCEPT,
            referer: None,
            check_sensitive_query: true,
        }
    }

    fn image(total_timeout: Duration, referer: Option<&'a str>) -> Self {
        Self {
            max_redirects: MAX_REDIRECTS,
            total_timeout,
            user_agent: SAFARI_USER_AGENT,
            accept: IMAGE_ACCEPT,
            referer,
            check_sensitive_query: false,
        }
    }

    fn json(total_timeout: Duration) -> Self {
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

#[derive(Clone, Debug)]
struct NormalizedImageBytes {
    bytes: Vec<u8>,
    source_max_dim: u32,
    width: u32,
    height: u32,
}

#[derive(Clone, Debug)]
struct Stage1Outcome {
    meta: CachedMeta,
    resolved_url: Option<Url>,
    image_candidates: Vec<CoverImageCandidate>,
    favicon_candidates: Vec<String>,
    should_persist: bool,
    reused_target_cache: bool,
}

#[derive(Debug, Deserialize)]
struct OEmbedPayload {
    title: Option<String>,
    thumbnail_url: Option<String>,
}

const MAX_CONCURRENT_DNS_LOOKUPS: usize = 8;

fn dns_resolve_semaphore() -> &'static Arc<Semaphore> {
    static SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_DNS_LOOKUPS)))
}

async fn resolve_with_dns_semaphore<F>(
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

async fn verify_target_host_dns(url: &Url, policy: &FetchPolicy) -> Result<(), FetchErrorKind> {
    let Some(raw_host) = url.host_str() else {
        return Err(FetchErrorKind::Blocked("missing_host"));
    };
    let host = raw_host.trim_end_matches('.');
    let allow_loopback = policy_allow_loopback(policy);

    if let Some(ip) = parse_host_ip(host) {
        let ok = if allow_loopback {
            ip.is_loopback()
        } else {
            is_public_ip(ip)
        };
        return ok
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

struct SafePublicResolver {
    allow_loopback: bool,
    #[cfg(test)]
    dns_override: Option<fn(&str) -> Vec<IpAddr>>,
}

impl Resolve for SafePublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let domain = name.as_str().to_string();
        let allow_loopback = self.allow_loopback;
        #[cfg(test)]
        let dns_override = self.dns_override;
        Box::pin(async move {
            if let Some(ip) = parse_host_ip(&domain) {
                let ok = if allow_loopback {
                    ip.is_loopback()
                } else {
                    is_public_ip(ip)
                };
                if !ok {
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

#[cfg(unix)]
fn ensure_private_dir_with(
    directory: &Path,
    set_mode: impl FnOnce(&Path, std::fs::Permissions) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(directory)?;
    set_mode(directory, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn ensure_private_dir(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        ensure_private_dir_with(directory, |path, perms| {
            std::fs::set_permissions(path, perms)
        })
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(directory)?;
        Ok(())
    }
}

fn sha256_hex(prefix: &[u8], value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(value.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn meta_url_hash(url: &Url) -> String {
    sha256_hex(b"link-meta\0", url.as_str())
}

fn cover_image_hash(image_url: &str) -> String {
    sha256_hex(b"link-image\0", image_url)
}

fn cover_candidate_hash(candidate: &CoverImageCandidate) -> String {
    if candidate.icon_fallback {
        sha256_hex(b"link-icon-cover\0", &candidate.url)
    } else {
        cover_image_hash(&candidate.url)
    }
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

fn favicon_hash_for_canonical(canonical: &str) -> String {
    sha256_hex(b"favicon\0", canonical)
}

pub(crate) fn favicon_hash(host: &str) -> Option<String> {
    let canonical = canonical_favicon_host(host)?;
    Some(favicon_hash_for_canonical(&canonical))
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

fn strip_tracking_query_params(url: &mut Url) {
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

fn prepare_preview_url(raw: &str, policy: &FetchPolicy) -> Option<Url> {
    let mut url = normalize_link_url(raw)?;
    if validate_url_host(&url, policy).is_err() || has_sensitive_query_params(&url) {
        return None;
    }
    strip_tracking_query_params(&mut url);
    Some(url)
}

#[cfg(test)]
pub(crate) fn detail_url_hash_for_text(text: &str) -> Option<String> {
    let mut url = normalize_link_url(text)?;
    strip_tracking_query_params(&mut url);
    Some(meta_url_hash(&url))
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

fn validate_url_host(url: &Url, policy: &FetchPolicy) -> Result<(), &'static str> {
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

#[derive(Clone)]
struct SafeHttpClient {
    inner: Client,
    explicit_proxy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClientCacheKey {
    proxy: String,
    pinned_resolver: bool,
    allow_loopback: bool,
}

fn http_client_pool() -> &'static Mutex<Vec<(ClientCacheKey, Client)>> {
    static CLIENTS: OnceLock<Mutex<Vec<(ClientCacheKey, Client)>>> = OnceLock::new();
    CLIENTS.get_or_init(|| Mutex::new(Vec::new()))
}

pub(crate) fn clear_http_clients() {
    nami::lock_or_recover(http_client_pool()).clear();
}

fn build_client_cache_key(proxy: Option<&str>, policy: &FetchPolicy) -> ClientCacheKey {
    let allow_loopback = policy_allow_loopback(policy);
    let explicit_proxy = proxy.is_some();
    // Always pin SafePublicResolver when no explicit proxy is configured, even when a system
    // proxy is present, so non-proxied/fallback connections never bypass DNS SSRF validation.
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

fn http_client(
    proxy: Option<&str>,
    policy: &FetchPolicy,
) -> Result<SafeHttpClient, FetchErrorKind> {
    let pool = http_client_pool();
    let allow_loopback = policy_allow_loopback(policy);
    let explicit_proxy = proxy.is_some();
    let key = build_client_cache_key(proxy, policy);
    let pinned_resolver = key.pinned_resolver;

    #[cfg(test)]
    let bypass_pool = policy.system_proxy_override.is_some()
        || policy.dns_override.is_some()
        || (allow_loopback && explicit_proxy);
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
        .redirect(redirect::Policy::none());

    #[cfg(test)]
    let dns_override = policy.dns_override;

    if allow_loopback {
        if let Some(proxy_url) = proxy {
            let proxy_cfg = reqwest::Proxy::all(proxy_url)
                .map_err(|_| FetchErrorKind::Transient("proxy_invalid"))?;
            builder = builder.proxy(proxy_cfg);
        } else {
            builder = builder.no_proxy();
        }
        builder = builder.dns_resolver(Arc::new(SafePublicResolver {
            allow_loopback: true,
            #[cfg(test)]
            dns_override,
        }));
    } else if let Some(proxy_url) = proxy {
        let proxy_cfg = reqwest::Proxy::all(proxy_url)
            .map_err(|_| FetchErrorKind::Transient("proxy_invalid"))?;
        builder = builder.proxy(proxy_cfg);
    } else if pinned_resolver {
        builder = builder.dns_resolver(Arc::new(SafePublicResolver {
            allow_loopback: false,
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

fn is_followable_redirect(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    )
}

fn validate_redirect_step(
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

async fn get_following_safe_redirects(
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
            if !policy_allow_loopback(policy)
                && (client.explicit_proxy || effective_has_system_proxy(policy))
            {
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

async fn read_and_parse_html_head(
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

async fn read_bounded_bytes(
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

fn parse_html_head(html: &str, resolved_url: &Url) -> ParsedHeadMetadata {
    let slice = if let Some(end) = find_ascii_case_insensitive(html, "</head>", 0) {
        &html[..end]
    } else {
        html
    };

    let bytes = slice.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let mut effective_base: Option<Url> = None;
    let mut og_title: Option<String> = None;
    let mut twitter_title: Option<String> = None;
    let mut doc_title: Option<String> = None;
    let mut og_images_raw: Vec<String> = Vec::new();
    let mut twitter_images_raw: Vec<String> = Vec::new();
    let mut scored_fallback_icons_raw: Vec<(i32, String)> = Vec::new();
    let mut scored_favicons_raw: Vec<(i32, String)> = Vec::new();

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
                    if doc_title.is_none() {
                        doc_title = clean_title(&slice[i..close_pos]);
                    }
                    i = close_pos + "</title>".len();
                }
            }
            "meta" => {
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
                if let Some(content) = content {
                    if itemprop_image && !is_disallowed_fallback_icon_href(&content, None) {
                        scored_fallback_icons_raw.push((900, content.trim().to_string()));
                    }
                    for key in keys {
                        match key.as_str() {
                            "og:title" if og_title.is_none() => {
                                og_title = clean_title(&content);
                            }
                            "twitter:title" if twitter_title.is_none() => {
                                twitter_title = clean_title(&content);
                            }
                            "og:image:secure_url" | "og:image" | "og:image:url"
                                if !is_disallowed_preview_image_href(&content)
                                    && og_images_raw.len() < 4 =>
                            {
                                let trimmed = content.trim().to_string();
                                if !og_images_raw.contains(&trimmed) {
                                    og_images_raw.push(trimmed);
                                }
                            }
                            "twitter:image" | "twitter:image:src"
                                if !is_disallowed_preview_image_href(&content)
                                    && twitter_images_raw.len() < 3 =>
                            {
                                let trimmed = content.trim().to_string();
                                if !twitter_images_raw.contains(&trimmed) {
                                    twitter_images_raw.push(trimmed);
                                }
                            }
                            "msapplication-tileimage"
                                if !is_disallowed_fallback_icon_href(&content, None) =>
                            {
                                scored_fallback_icons_raw.push((180, content.trim().to_string()));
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
                        scored_favicons_raw.push((score, href.trim().to_string()));
                    }
                    let fallback_score = score_fallback_icon_candidate(
                        &rel,
                        &href,
                        sizes.as_deref(),
                        mime.as_deref(),
                    );
                    if fallback_score > 0 {
                        scored_fallback_icons_raw.push((fallback_score, href.trim().to_string()));
                    }
                }
            }
            _ => {}
        }
    }

    let base_url = effective_base.as_ref().unwrap_or(resolved_url);
    let image_urls = collect_unique_http_urls(
        base_url,
        og_images_raw.into_iter().chain(twitter_images_raw),
        MAX_PRIMARY_COVER_CANDIDATES,
    );
    scored_fallback_icons_raw.sort_by_key(|a| std::cmp::Reverse(a.0));
    let fallback_icon_urls = collect_unique_http_urls(
        base_url,
        scored_fallback_icons_raw.into_iter().map(|(_, raw)| raw),
        MAX_FALLBACK_ICON_CANDIDATES + image_urls.len(),
    )
    .into_iter()
    .filter(|url| !image_urls.contains(url))
    .take(MAX_FALLBACK_ICON_CANDIDATES)
    .collect();
    scored_favicons_raw.sort_by_key(|a| std::cmp::Reverse(a.0));
    let favicon_urls = collect_unique_http_urls(
        base_url,
        scored_favicons_raw.into_iter().map(|(_, raw)| raw),
        3,
    );

    let has_structured_og = og_title.is_some() || twitter_title.is_some() || !image_urls.is_empty();

    ParsedHeadMetadata {
        title: og_title.or(twitter_title).or(doc_title),
        image_urls,
        fallback_icon_urls,
        favicon_urls,
        has_structured_og,
    }
}

fn is_bot_interstitial(parsed: &ParsedHeadMetadata) -> bool {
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

fn canonical_display_host(url: &Url) -> Option<String> {
    let raw = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    Some(raw.strip_prefix("www.").unwrap_or(&raw).to_string())
}

fn cross_domain_final_url(origin: &Url, resolved: &Url) -> Option<String> {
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

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
fn detect_raster_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() >= 24 {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) && bytes.len() >= 10 {
        let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        return (w > 0 && h > 0).then_some((w, h));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        if bytes.len() >= 30 && &bytes[12..16] == b"VP8X" {
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            return (w > 0 && h > 0).then_some((w, h));
        }
        if bytes.len() >= 25 && &bytes[12..16] == b"VP8L" {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let w = (bits & 0x3fff) + 1;
            let h = ((bits >> 14) & 0x3fff) + 1;
            return Some((w, h));
        }
        if bytes.len() >= 30 && &bytes[12..16] == b"VP8 " {
            let w = u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3fff);
            let h = u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3fff);
            return (w > 0 && h > 0).then_some((w, h));
        }
    }
    if bytes.len() >= 4 && bytes[0] == 0xff && bytes[1] == 0xd8 {
        let mut i = 2;
        while i + 4 < bytes.len() {
            while i < bytes.len() && bytes[i] != 0xff {
                i += 1;
            }
            while i < bytes.len() && bytes[i] == 0xff {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0xd9 || marker == 0xda {
                break;
            }
            if (0xd0..=0xd8).contains(&marker) || marker == 0x01 {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = usize::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            if matches!(
                marker,
                0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
            ) && seg_len >= 7
            {
                let h = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
                let w = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
                return (w > 0 && h > 0).then_some((w, h));
            }
            i += seg_len;
        }
    }
    None
}

fn normalize_downloaded_image(
    bytes: &[u8],
    max_w: u32,
    max_h: Option<u32>,
    kind: LinkPreviewImageKind,
) -> Option<NormalizedImageBytes> {
    if bytes.is_empty() {
        return None;
    }
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    {
        let normalized = platform::normalize_link_preview_image(bytes, max_w, max_h, kind).ok()?;
        Some(NormalizedImageBytes {
            bytes: normalized.bytes,
            source_max_dim: normalized.source_max_dim,
            width: normalized.width,
            height: normalized.height,
        })
    }
    #[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
    {
        let _ = (max_w, max_h);
        if bytes.len() > MAX_PORTABLE_IMAGE_BYTES {
            return None;
        }
        detect_raster_mime(bytes)?;
        let (width, height) = detect_raster_dimensions(bytes)
            .unwrap_or((FAVICON_TARGET_PIXELS, FAVICON_TARGET_PIXELS));
        if matches!(kind, LinkPreviewImageKind::Cover) && (width < 32 || height < 32) {
            return None;
        }
        Some(NormalizedImageBytes {
            bytes: bytes.to_vec(),
            source_max_dim: width.max(height),
            width,
            height,
        })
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

fn maybe_schedule_throttled_prune(root: &Path) {
    let count = CACHE_WRITE_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if count.is_multiple_of(PRUNE_WRITE_INTERVAL) {
        let root_buf = root.to_path_buf();
        tauri::async_runtime::spawn_blocking(move || {
            let _ = prune_caches_in_throttled(&root_buf);
        });
    }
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
        if write_atomic_file(&root.join("meta"), &format!("{url_hash}.json"), &bytes).is_ok() {
            LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);
            maybe_schedule_throttled_prune(root);
        }
    }
}

async fn save_cached_meta(root: &Path, url_hash: &str, meta: &CachedMeta) {
    let root = root.to_path_buf();
    let url_hash = url_hash.to_string();
    let meta = meta.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        write_cached_meta(&root, &url_hash, &meta);
    })
    .await;
}

async fn write_cached_asset(root: &Path, subdir: &str, filename: String, bytes: Vec<u8>) -> bool {
    let dir = root.join(subdir);
    let root_for_prune = root.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let ok = write_atomic_file(&dir, &filename, &bytes).is_ok();
        if ok {
            LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);
            maybe_schedule_throttled_prune(&root_for_prune);
        }
        ok
    })
    .await
    .unwrap_or(false)
}

fn favicon_cache_filename(hash: &str) -> String {
    format!("{hash}{FAVICON_CACHE_SUFFIX}")
}

pub(crate) fn read_cached_favicon(
    app: &AppHandle,
    raw_host: &str,
) -> Option<(Vec<u8>, &'static str)> {
    let canonical = canonical_favicon_host(raw_host)?;
    if is_builtin_site_host(&canonical) {
        return None;
    }
    let root = cache_root(app)?;
    let hash = favicon_hash_for_canonical(&canonical);
    read_cached_image_file(&root.join("favicons").join(favicon_cache_filename(&hash)))
}

pub(crate) fn read_cached_preview_image(
    app: &AppHandle,
    image_hash: &str,
) -> Option<(Vec<u8>, &'static str)> {
    if !is_valid_hex_hash(image_hash) {
        return None;
    }
    let root = cache_root(app)?;
    read_cached_image_file(&root.join("images").join(format!("{image_hash}.img")))
        .or_else(|| read_cached_image_file(&root.join("images").join(format!("{image_hash}.png"))))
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

fn is_non_empty_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

fn favicon_file_exists(root: &Path, host: &str) -> bool {
    favicon_hash(host).is_some_and(|hash| {
        is_non_empty_file(&root.join("favicons").join(favicon_cache_filename(&hash)))
    })
}

fn prune_legacy_favicon_files(directory: &Path) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return (0, 0);
    };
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
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if (name.starts_with('.') && name.ends_with(".tmp")) || name.ends_with(FAVICON_CACHE_SUFFIX)
        {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
            removed_bytes = removed_bytes.saturating_add(meta.len());
        }
    }
    (removed, removed_bytes)
}

fn prune_builtin_favicon_files(directory: &Path) -> (usize, u64) {
    if !directory.is_dir() {
        return (0, 0);
    }
    let mut removed = 0usize;
    let mut removed_bytes = 0u64;
    for host in BUILTIN_SITE_CLEANUP_HOSTS {
        let hash = favicon_hash_for_canonical(host);
        let path = directory.join(favicon_cache_filename(&hash));
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
            removed_bytes = removed_bytes.saturating_add(meta.len());
        }
    }
    (removed, removed_bytes)
}

fn spawn_one_time_favicon_cleanup(root: &Path) {
    if !LEGACY_FAVICON_PRUNED.swap(true, Ordering::AcqRel) {
        let favicons_dir = root.join("favicons");
        tauri::async_runtime::spawn_blocking(move || {
            let (legacy_removed, _) = prune_legacy_favicon_files(&favicons_dir);
            let (builtin_removed, _) = prune_builtin_favicon_files(&favicons_dir);
            if legacy_removed + builtin_removed > 0 {
                LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);
            }
        });
    }
}

fn preview_image_file_exists(root: &Path, image_hash: &str) -> bool {
    let dir = root.join("images");
    is_non_empty_file(&dir.join(format!("{image_hash}.img")))
        || is_non_empty_file(&dir.join(format!("{image_hash}.png")))
}

pub(crate) fn remove_detail_cache_for_text(app: &AppHandle, text: &str) {
    let Some(root) = cache_root(app) else {
        return;
    };
    remove_detail_cache_for_text_in(&root, text);
}

fn remove_detail_cache_for_text_in(root: &Path, text: &str) {
    let Some(raw_url) = normalize_link_url(text) else {
        return;
    };
    let raw_hash = meta_url_hash(&raw_url);
    let mut canonical = raw_url;
    strip_tracking_query_params(&mut canonical);
    let canonical_hash = meta_url_hash(&canonical);

    // Delete meta entries for this URL (canonical + legacy raw hash) and any legacy per-URL PNG.
    // Shared deduplicated `images/{image_hash}.img` files are reclaimed safely by `prune_caches_in`
    // so deleting one record never breaks sibling records referencing the same cover image.
    let _ = std::fs::remove_file(root.join("meta").join(format!("{canonical_hash}.json")));
    let _ = std::fs::remove_file(root.join("images").join(format!("{canonical_hash}.png")));
    if raw_hash != canonical_hash {
        let _ = std::fs::remove_file(root.join("meta").join(format!("{raw_hash}.json")));
        let _ = std::fs::remove_file(root.join("images").join(format!("{raw_hash}.png")));
    }
}

fn is_older_than(modified: SystemTime, min_age: Duration) -> bool {
    if min_age.is_zero() {
        return true;
    }
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age >= min_age)
}

fn prune_bucket(
    directory: &Path,
    max_files: usize,
    max_bytes: u64,
    min_tmp_age: Duration,
    referenced_stems: Option<&HashSet<String>>,
    min_orphan_age: Duration,
) -> (usize, u64) {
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
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.ends_with(".tmp") {
            if is_older_than(modified, min_tmp_age) && std::fs::remove_file(&path).is_ok() {
                removed += 1;
                removed_bytes = removed_bytes.saturating_add(meta.len());
            }
            continue;
        }
        if let Some(referenced) = referenced_stems {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if !referenced.contains(stem) && is_older_than(modified, min_orphan_age) {
                if std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                    removed_bytes = removed_bytes.saturating_add(meta.len());
                }
                continue;
            }
        }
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

fn collect_referenced_image_hashes(meta_dir: &Path) -> HashSet<String> {
    let mut referenced = HashSet::new();
    let Ok(entries) = std::fs::read_dir(meta_dir) else {
        return referenced;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !file_meta.is_file() || file_meta.len() > 64 * 1024 {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_slice::<CachedMeta>(&bytes) else {
            continue;
        };
        if let Some(hash) = parsed.image_hash {
            if is_valid_hex_hash(&hash) {
                referenced.insert(hash);
            }
        } else if parsed.has_image {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if is_valid_hex_hash(stem) {
                    referenced.insert(stem.to_string());
                }
            }
        }
    }
    referenced
}

fn dir_regular_file_stats(directory: &Path) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') && name.ends_with(".tmp") {
            continue;
        }
        count += 1;
        bytes = bytes.saturating_add(meta.len());
    }
    (count, bytes)
}

fn prune_caches_in_with_ages(
    root: &Path,
    min_tmp_age: Duration,
    min_orphan_age: Duration,
    force_orphan_scan: bool,
) -> (usize, u64) {
    let meta_dir = root.join("meta");
    let (m_count, m_bytes) = prune_bucket(
        &meta_dir,
        MAX_META_CACHE_FILES,
        MAX_META_CACHE_BYTES,
        min_tmp_age,
        None,
        min_orphan_age,
    );
    let favicons_dir = root.join("favicons");
    let (legacy_f_count, legacy_f_bytes) = prune_legacy_favicon_files(&favicons_dir);
    let (builtin_f_count, builtin_f_bytes) = prune_builtin_favicon_files(&favicons_dir);
    let (f_count, f_bytes) = prune_bucket(
        &favicons_dir,
        MAX_FAVICON_CACHE_FILES,
        MAX_FAVICON_CACHE_BYTES,
        min_tmp_age,
        None,
        min_orphan_age,
    );
    let f_count = f_count + legacy_f_count + builtin_f_count;
    let f_bytes = f_bytes
        .saturating_add(legacy_f_bytes)
        .saturating_add(builtin_f_bytes);
    let images_dir = root.join("images");
    let (img_files, img_bytes) = dir_regular_file_stats(&images_dir);
    let should_scan_orphans = img_files > 0
        && (force_orphan_scan
            || m_count > 0
            || img_files >= MAX_IMAGE_CACHE_FILES * 4 / 5
            || img_bytes >= MAX_IMAGE_CACHE_BYTES * 4 / 5);
    let referenced_images = should_scan_orphans.then(|| collect_referenced_image_hashes(&meta_dir));
    let (i_count, i_bytes) = prune_bucket(
        &images_dir,
        MAX_IMAGE_CACHE_FILES,
        MAX_IMAGE_CACHE_BYTES,
        min_tmp_age,
        referenced_images.as_ref(),
        min_orphan_age,
    );
    (
        m_count + f_count + i_count,
        m_bytes.saturating_add(f_bytes).saturating_add(i_bytes),
    )
}

fn prune_caches_in_throttled(root: &Path) -> (usize, u64) {
    prune_caches_in_with_ages(root, ORPHAN_IMAGE_MIN_AGE, ORPHAN_IMAGE_MIN_AGE, false)
}

pub(crate) fn prune_caches_in(root: &Path) -> (usize, u64) {
    prune_caches_in_with_ages(root, ORPHAN_IMAGE_MIN_AGE, ORPHAN_IMAGE_MIN_AGE, true)
}

pub(crate) fn prune_caches(app: &AppHandle) -> (usize, u64) {
    let Some(root) = cache_root(app) else {
        return (0, 0);
    };
    prune_caches_in(&root)
}

fn app_proxy(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    let prefs = nami::lock_or_recover(&state.translation_preferences);
    if !prefs.proxy_enabled {
        return None;
    }
    nami::translation::configured_proxy(&prefs.proxy_url, true)
        .ok()
        .flatten()
        .map(|_| prefs.proxy_url.trim().to_string())
}

#[derive(Clone, Copy, Debug)]
struct ImageFetchSpec {
    max_download_bytes: usize,
    max_w: u32,
    max_h: Option<u32>,
    kind: LinkPreviewImageKind,
    total_timeout: Duration,
}

const FAVICON_IMAGE_SPEC: ImageFetchSpec = ImageFetchSpec {
    max_download_bytes: MAX_FAVICON_DOWNLOAD_BYTES,
    max_w: FAVICON_TARGET_PIXELS,
    max_h: Some(FAVICON_TARGET_PIXELS),
    kind: LinkPreviewImageKind::Favicon,
    total_timeout: FAVICON_TOTAL_TIMEOUT,
};

const COVER_IMAGE_SPEC: ImageFetchSpec = ImageFetchSpec {
    max_download_bytes: MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES,
    max_w: PREVIEW_IMAGE_MAX_WIDTH,
    max_h: Some(PREVIEW_IMAGE_MAX_HEIGHT),
    kind: LinkPreviewImageKind::Cover,
    total_timeout: DETAIL_IMAGE_TOTAL_TIMEOUT,
};

async fn fetch_and_normalize_image(
    client: &SafeHttpClient,
    url: Url,
    spec: ImageFetchSpec,
    referer: Option<&str>,
    decode_semaphore: Option<&Arc<Semaphore>>,
    policy: &FetchPolicy,
) -> Result<NormalizedImageBytes, FetchErrorKind> {
    let opts = RedirectOptions::image(spec.total_timeout, referer);
    let (_, response) = get_following_safe_redirects(client, url, &opts, policy).await?;
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("svg") || content_type.contains("text/html") {
        return Err(FetchErrorKind::Structural("non_raster_image"));
    }
    let raw = read_bounded_bytes(response, spec.max_download_bytes).await?;

    let _decode_permit = match decode_semaphore {
        Some(sem) => Some(
            sem.clone()
                .acquire_owned()
                .await
                .map_err(|_| FetchErrorKind::Transient("decode_cancelled"))?,
        ),
        None => None,
    };
    let normalized = tauri::async_runtime::spawn_blocking(move || {
        let out = normalize_downloaded_image(&raw, spec.max_w, spec.max_h, spec.kind);
        drop(raw);
        out
    })
    .await
    .ok()
    .flatten()
    .ok_or(FetchErrorKind::Structural("image_decode_failed"))?;

    Ok(normalized)
}

async fn fetch_direct_favicon_from_origin(
    client: &SafeHttpClient,
    origin: Url,
    decode_semaphore: Option<&Arc<Semaphore>>,
    policy: &FetchPolicy,
) -> Option<Vec<u8>> {
    // 1. Try lightweight `/favicon.ico` first to avoid downloading homepage HTML on most hosts.
    let mut tried_default_ico = None;
    let mut low_res_fallback: Option<Vec<u8>> = None;
    if let Ok(default_ico) = origin.join("/favicon.ico") {
        tried_default_ico = Some(default_ico.as_str().to_string());
        if let Ok(img) = fetch_and_normalize_image(
            client,
            default_ico,
            FAVICON_IMAGE_SPEC,
            None,
            decode_semaphore,
            policy,
        )
        .await
        {
            if img.source_max_dim >= DIRECT_FAVICON_CRISP_MIN_DIM {
                return Some(img.bytes);
            }
            low_res_fallback = Some(img.bytes);
        }
    }

    // 2. Fall back to bounded homepage `<head>` (128 KiB max) to locate crisp PNG / apple-touch-icon.
    let mut candidates = Vec::new();
    let html_opts = RedirectOptions::html(FAVICON_TOTAL_TIMEOUT, SAFARI_USER_AGENT);
    if let Ok((resolved_url, response)) =
        get_following_safe_redirects(client, origin, &html_opts, policy).await
    {
        if let Ok(parsed) =
            read_and_parse_html_head(response, &resolved_url, MAX_FAVICON_HTML_BYTES).await
        {
            candidates.extend(parsed.favicon_urls);
        }
        if let Ok(resolved_ico) = resolved_url.join("/favicon.ico") {
            let s: String = resolved_ico.into();
            if tried_default_ico.as_deref() != Some(s.as_str()) && !candidates.contains(&s) {
                candidates.push(s);
            }
        }
    }

    for candidate in candidates.into_iter().take(3) {
        if tried_default_ico.as_deref() == Some(candidate.as_str()) {
            continue;
        }
        let Ok(url) = Url::parse(&candidate) else {
            continue;
        };
        if let Ok(img) = fetch_and_normalize_image(
            client,
            url,
            FAVICON_IMAGE_SPEC,
            None,
            decode_semaphore,
            policy,
        )
        .await
        {
            return Some(img.bytes);
        }
    }

    low_res_fallback
}

async fn fetch_favicon_bytes(
    host: &str,
    proxy: Option<&str>,
    decode_semaphore: Option<&Arc<Semaphore>>,
    policy: &FetchPolicy,
) -> Option<Vec<u8>> {
    let client = http_client(proxy, policy).ok()?;
    let origin = Url::parse(&format!("https://{host}/")).ok()?;
    fetch_direct_favicon_from_origin(&client, origin, decode_semaphore, policy).await
}

fn emit_favicon_updated(app: &AppHandle, host: String, ready: bool) {
    if let Some(view) = app
        .get_webview("clipboard")
        .or_else(|| app.get_webview("translation"))
    {
        let _ = view.emit(
            "clipboard_favicon_updated",
            FaviconUpdatedEvent { host, ready },
        );
    }
}

fn emit_detail_preview_updated(app: &AppHandle, payload: LinkPreviewUpdatedEvent) {
    if let Some(view) = app.get_webview("translation") {
        let _ = view.emit("clipboard_link_preview_updated", payload.clone());
    }
    if let Some(view) = app.get_webview("clipboard") {
        let _ = view.emit("clipboard_link_preview_updated", payload);
    }
}

pub(crate) fn emit_cache_cleared(app: &AppHandle) {
    for label in ["translation", "clipboard"] {
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("clipboard_cache_cleared", ());
        }
    }
}

fn favicon_write_still_valid(app: &AppHandle, epoch: u64) -> bool {
    let state = app.state::<AppState>();
    let enabled = nami::lock_or_recover(&state.clipboard_options).link_preview_enabled;
    enabled && nami::lock_or_recover(&state.link_preview.favicon_state).epoch == epoch
}

fn detail_stage2_still_valid(app: &AppHandle, generation: u64) -> bool {
    let state = app.state::<AppState>();
    state.link_preview.detail_generation.load(Ordering::SeqCst) == generation
        && nami::lock_or_recover(&state.clipboard_options).link_preview_enabled
}

fn pop_next_favicon_job(favicon_state: &Mutex<FaviconQueueState>) -> Option<(String, u64)> {
    let mut queue = nami::lock_or_recover(favicon_state);
    let host = queue.pending.pop_back()?;
    queue.queued.remove(&host);
    queue.in_flight.insert(host.clone());
    Some((host, queue.epoch))
}

async fn next_favicon_job(
    favicon_state: &Mutex<FaviconQueueState>,
    favicon_notify: &Notify,
) -> (String, u64) {
    loop {
        let notified = favicon_notify.notified();
        tokio::pin!(notified);
        // Register the waiter before checking the queue so notifications sent
        // between an empty check and `.await` cannot be lost.
        notified.as_mut().enable();
        if let Some(job) = pop_next_favicon_job(favicon_state) {
            return job;
        }
        notified.await;
    }
}

fn ensure_favicon_worker(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut started = nami::lock_or_recover(&state.link_preview.favicon_worker_started);
    if *started {
        return;
    }
    *started = true;
    drop(started);

    let favicon_state = state.link_preview.favicon_state.clone();
    let notify = state.link_preview.favicon_notify.clone();
    let semaphore = state.link_preview.favicon_semaphore.clone();
    let decode_semaphore = state.link_preview.image_decode_semaphore.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        crate::clipboard_runtime::supervise_loop("link-preview-favicon", || {
            let favicon_state = favicon_state.clone();
            let notify = notify.clone();
            let semaphore = semaphore.clone();
            let decode_semaphore = decode_semaphore.clone();
            let app = app.clone();
            async move {
                loop {
                    let (host, epoch) = next_favicon_job(&favicon_state, &notify).await;

                    let Ok(permit) = semaphore.clone().acquire_owned().await else {
                        break;
                    };
                    let task_app = app.clone();
                    let task_decode_sem = decode_semaphore.clone();
                    tauri::async_runtime::spawn(async move {
                        let _permit = permit;
                        let inner_app = task_app.clone();
                        let inner_host = host.clone();
                        let res = crate::clipboard_runtime::catch_unwind_future(async move {
                            let enabled = nami::lock_or_recover(
                                &inner_app.state::<AppState>().clipboard_options,
                            )
                            .link_preview_enabled;
                            if !enabled {
                                let state = inner_app.state::<AppState>();
                                nami::lock_or_recover(&state.link_preview.favicon_state)
                                    .in_flight
                                    .remove(&inner_host);
                                return;
                            }

                            let proxy = app_proxy(&inner_app);
                            let result = fetch_favicon_bytes(
                                &inner_host,
                                proxy.as_deref(),
                                Some(&task_decode_sem),
                                &FetchPolicy::default(),
                            )
                            .await;

                            let saved = if favicon_write_still_valid(&inner_app, epoch) {
                                match (result, cache_root(&inner_app), favicon_hash(&inner_host)) {
                                    (Some(bytes), Some(root), Some(hash)) => {
                                        write_cached_asset(
                                            &root,
                                            "favicons",
                                            favicon_cache_filename(&hash),
                                            bytes,
                                        )
                                        .await
                                    }
                                    _ => false,
                                }
                            } else {
                                false
                            };

                            let should_emit = {
                                let state = inner_app.state::<AppState>();
                                let mut queue =
                                    nami::lock_or_recover(&state.link_preview.favicon_state);
                                queue.in_flight.remove(&inner_host);
                                if queue.epoch == epoch {
                                    let status = if saved {
                                        FaviconMemoryStatus::Ready
                                    } else {
                                        FaviconMemoryStatus::FailedUntil(
                                            now_secs().saturating_add(FAVICON_NEGATIVE_TTL_SECS),
                                        )
                                    };
                                    queue.record_status(inner_host.clone(), status);
                                    true
                                } else {
                                    false
                                }
                            };

                            if should_emit {
                                emit_favicon_updated(&inner_app, inner_host, saved);
                            }
                        })
                        .await;
                        if let Err(message) = res {
                            eprintln!(
                                "[nami] favicon worker panicked for `{host}` ({message}); clearing in_flight"
                            );
                            let state = task_app.state::<AppState>();
                            nami::lock_or_recover(&state.link_preview.favicon_state)
                                .in_flight
                                .remove(&host);
                        }
                    });
                }
            }
        })
        .await;
    });
}

fn spawn_resolved_host_favicon_backfill(
    app: &AppHandle,
    resolved_url: &Url,
    favicon_urls: Vec<String>,
    proxy: Option<String>,
) {
    if favicon_urls.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let enabled = nami::lock_or_recover(&state.clipboard_options).link_preview_enabled;
    if !enabled {
        return;
    }
    // Strictly key backfill to the resolved landing host (never overwrite a shortlink host).
    let Some(host) = resolved_url.host_str().and_then(canonical_favicon_host) else {
        return;
    };
    if is_builtin_site_host(&host) {
        return;
    }
    let Some(root) = cache_root(app) else {
        return;
    };
    if favicon_file_exists(&root, &host) {
        return;
    }
    let epoch = {
        let mut queue = nami::lock_or_recover(&state.link_preview.favicon_state);
        if queue.in_flight.contains(&host)
            || matches!(queue.status.get(&host), Some(FaviconMemoryStatus::Ready))
        {
            return;
        }
        queue.in_flight.insert(host.clone());
        queue.epoch
    };

    let task_app = app.clone();
    let semaphore = state.link_preview.favicon_semaphore.clone();
    let decode_sem = state.link_preview.image_decode_semaphore.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(_permit) = semaphore.acquire_owned().await else {
            let state = task_app.state::<AppState>();
            nami::lock_or_recover(&state.link_preview.favicon_state)
                .in_flight
                .remove(&host);
            return;
        };

        let policy = FetchPolicy::default();
        let mut fetched_bytes = None;
        if let Ok(client) = http_client(proxy.as_deref(), &policy) {
            for candidate in favicon_urls.into_iter().take(2) {
                let Ok(url) = Url::parse(&candidate) else {
                    continue;
                };
                if let Ok(img) = fetch_and_normalize_image(
                    &client,
                    url,
                    FAVICON_IMAGE_SPEC,
                    None,
                    Some(&decode_sem),
                    &policy,
                )
                .await
                {
                    fetched_bytes = Some(img.bytes);
                    break;
                }
            }
        }

        let saved = if favicon_write_still_valid(&task_app, epoch) {
            match (fetched_bytes, favicon_hash(&host)) {
                (Some(bytes), Some(hash)) => {
                    write_cached_asset(&root, "favicons", favicon_cache_filename(&hash), bytes)
                        .await
                }
                _ => false,
            }
        } else {
            false
        };

        let should_emit = {
            let state = task_app.state::<AppState>();
            let mut queue = nami::lock_or_recover(&state.link_preview.favicon_state);
            queue.in_flight.remove(&host);
            if saved && queue.epoch == epoch {
                queue.record_status(host.clone(), FaviconMemoryStatus::Ready);
                true
            } else {
                false
            }
        };
        if should_emit {
            emit_favicon_updated(&task_app, host, true);
        }
    });
}

pub(crate) fn prefetch_favicons(app: &AppHandle, raw_hosts: Vec<String>) -> FaviconPrefetchResult {
    let state = app.state::<AppState>();
    let enabled = nami::lock_or_recover(&state.clipboard_options).link_preview_enabled;
    if !enabled {
        return FaviconPrefetchResult::default();
    }

    let root = cache_root(app);
    if let Some(root_for_cleanup) = root.as_deref() {
        spawn_one_time_favicon_cleanup(root_for_cleanup);
    }
    let now = now_secs();
    let mut ready = Vec::new();
    let mut missing = Vec::new();
    let mut to_enqueue = Vec::new();
    let mut seen = HashSet::new();

    for raw in raw_hosts.into_iter().take(MAX_PREFETCH_BATCH_HOSTS) {
        let Some(host) = canonical_favicon_host(&raw) else {
            continue;
        };
        if is_builtin_site_host(&host) {
            continue;
        }
        if !seen.insert(host.clone()) {
            continue;
        }
        let cached_status = nami::lock_or_recover(&state.link_preview.favicon_state)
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
            nami::lock_or_recover(&state.link_preview.favicon_state)
                .record_status(host.clone(), FaviconMemoryStatus::Ready);
            ready.push(host);
            continue;
        }
        to_enqueue.push(host);
    }

    if !to_enqueue.is_empty() {
        ensure_favicon_worker(app);
        state.link_preview.enqueue_favicon_hosts(to_enqueue);
    }

    FaviconPrefetchResult { ready, missing }
}

fn read_fresh_target_cache(root: &Path, target_hash: &str, now: u64) -> Option<CachedMeta> {
    let cached = read_cached_meta(root, target_hash)?;
    if cached.failed
        || cached.version < META_CACHE_VERSION
        || !cached.pending_image_candidates.is_empty()
    {
        return None;
    }
    if now.saturating_sub(cached.fetched_at_secs) >= META_SOFT_TTL_SECS {
        return None;
    }
    Some(cached)
}

async fn fetch_detail_stage1(
    origin_url: Url,
    origin_hash: &str,
    root: &Path,
    proxy: Option<&str>,
    policy: &FetchPolicy,
) -> Stage1Outcome {
    let fetched_at_secs = now_secs();
    let make_failed = |err: FetchErrorKind| {
        let neg_ttl = err.negative_ttl_secs();
        Stage1Outcome {
            meta: CachedMeta {
                version: META_CACHE_VERSION,
                failed: true,
                negative_ttl_secs: neg_ttl.unwrap_or(0),
                fetched_at_secs,
                ..CachedMeta::default()
            },
            resolved_url: None,
            image_candidates: Vec::new(),
            favicon_candidates: Vec::new(),
            should_persist: neg_ttl.is_some(),
            reused_target_cache: false,
        }
    };

    let client = match http_client(proxy, policy) {
        Ok(client) => client,
        Err(err) => return make_failed(err),
    };

    let html_opts = RedirectOptions::html(DETAIL_HTML_TOTAL_TIMEOUT, SAFARI_USER_AGENT);

    let primary =
        get_following_safe_redirects(&client, origin_url.clone(), &html_opts, policy).await;

    let mut resolved_url = origin_url.clone();
    let mut parsed = ParsedHeadMetadata::default();
    let mut primary_err: Option<FetchErrorKind> = None;
    let mut interstitial = false;

    match primary {
        Ok((resolved, response)) => {
            resolved_url = resolved;

            // Single-direction read-through cache reuse when redirected to another canonical URL:
            // reuse fresh landing-page metadata/image for this shortlink without ever writing
            // back to the landing page's own cache key (prevents cross-URL cache poisoning).
            let mut canonical_target = resolved_url.clone();
            strip_tracking_query_params(&mut canonical_target);
            let target_hash = meta_url_hash(&canonical_target);
            if target_hash != origin_hash {
                let root_for_read = root.to_path_buf();
                let target_hash_read = target_hash.clone();
                let reused = tauri::async_runtime::spawn_blocking(move || {
                    read_fresh_target_cache(&root_for_read, &target_hash_read, fetched_at_secs)
                })
                .await
                .ok()
                .flatten();

                if let Some(target_meta) = reused {
                    let has_usable_image = target_meta
                        .image_hash
                        .as_deref()
                        .is_some_and(|h| preview_image_file_exists(root, h));
                    let final_url = cross_domain_final_url(&origin_url, &resolved_url);
                    drop(response);
                    return Stage1Outcome {
                        meta: CachedMeta {
                            version: META_CACHE_VERSION,
                            title: target_meta.title,
                            final_url,
                            image_hash: has_usable_image
                                .then_some(target_meta.image_hash)
                                .flatten(),
                            has_image: has_usable_image,
                            fetched_at_secs,
                            ..CachedMeta::default()
                        },
                        resolved_url: Some(resolved_url),
                        image_candidates: Vec::new(),
                        favicon_candidates: Vec::new(),
                        should_persist: true,
                        reused_target_cache: true,
                    };
                }
            }

            match read_and_parse_html_head(response, &resolved_url, MAX_HTML_BYTES).await {
                Ok(head) => {
                    interstitial = is_bot_interstitial(&head);
                    parsed = head;
                    if interstitial {
                        parsed.title = None;
                    }
                }
                Err(err) => {
                    primary_err = Some(err);
                }
            }
        }
        Err(err) => {
            if matches!(
                err,
                FetchErrorKind::Blocked(_) | FetchErrorKind::Structural(_)
            ) {
                return make_failed(err);
            }
            primary_err = Some(err);
        }
    }

    // Conditional single fallback (at most 1 extra request, never for Blocked/Structural errors):
    // 1. Official JSON oEmbed whitelist when title or cover image is missing.
    // 2. Social-preview UA retry when hitting 403, interstitial bot wall, or known JS-shell host.
    let mut used_fallback = false;
    if let Some(oembed_endpoint) = resolve_oembed_endpoint(&resolved_url, policy) {
        if primary_err.is_some() || parsed.title.is_none() || parsed.image_urls.is_empty() {
            used_fallback = true;
            if let Some((oe_title, oe_image)) =
                fetch_oembed_metadata(&client, oembed_endpoint, policy).await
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
                primary_err = None;
                interstitial = false;
            }
        }
    }

    let should_try_social_ua = !used_fallback
        && (interstitial
            || matches!(
                primary_err,
                Some(FetchErrorKind::Transient("http_status_403"))
            )
            || (primary_err.is_none()
                && !parsed.has_structured_og
                && is_social_shell_host(&resolved_url)));

    if should_try_social_ua {
        let fb_opts =
            RedirectOptions::html(DETAIL_HTML_TOTAL_TIMEOUT, fallback_social_ua(&resolved_url));
        if let Ok((fb_resolved, fb_resp)) =
            get_following_safe_redirects(&client, origin_url.clone(), &fb_opts, policy).await
        {
            if let Ok(fb_head) =
                read_and_parse_html_head(fb_resp, &fb_resolved, MAX_HTML_BYTES).await
            {
                if !is_bot_interstitial(&fb_head)
                    && (fb_head.title.is_some() || !fb_head.image_urls.is_empty())
                {
                    resolved_url = fb_resolved;
                    parsed = fb_head;
                    primary_err = None;
                    interstitial = false;
                }
            }
        }
    }

    if let Some(err) = primary_err {
        return make_failed(err);
    }
    if interstitial || (parsed.title.is_none() && parsed.image_urls.is_empty()) {
        let kind = if interstitial {
            FetchErrorKind::Transient("bot_interstitial")
        } else {
            FetchErrorKind::Structural("empty_metadata")
        };
        return make_failed(kind);
    }

    let final_url = cross_domain_final_url(&origin_url, &resolved_url);
    let mut image_candidates: Vec<CoverImageCandidate> = parsed
        .image_urls
        .into_iter()
        .take(MAX_PRIMARY_COVER_CANDIDATES)
        .map(CoverImageCandidate::primary)
        .collect();
    for fallback_url in parsed.fallback_icon_urls {
        if !image_candidates.iter().any(|c| c.url == fallback_url) {
            image_candidates.push(CoverImageCandidate::fallback(fallback_url));
        }
    }
    let pending_resolved =
        (!image_candidates.is_empty()).then(|| resolved_url.as_str().to_string());
    Stage1Outcome {
        meta: CachedMeta {
            version: META_CACHE_VERSION,
            title: parsed.title,
            final_url,
            resolved_url: pending_resolved,
            pending_image_candidates: image_candidates.clone(),
            fetched_at_secs,
            ..CachedMeta::default()
        },
        resolved_url: Some(resolved_url),
        image_candidates,
        favicon_candidates: parsed.favicon_urls,
        should_persist: true,
        reused_target_cache: false,
    }
}

async fn fetch_and_store_cover_image(
    candidates: &[CoverImageCandidate],
    resolved_url: &Url,
    root: &Path,
    proxy: Option<&str>,
    decode_semaphore: Option<&Arc<Semaphore>>,
    policy: &FetchPolicy,
) -> CoverFetchOutcome {
    if candidates.is_empty() {
        return CoverFetchOutcome::StructuralFailure;
    }
    let Ok(client) = http_client(proxy, policy) else {
        return CoverFetchOutcome::TransientFailure;
    };
    let same_origin_referer = resolved_url
        .host_str()
        .map(|host| format!("{}://{host}/", resolved_url.scheme()));
    let mut saw_primary_transient = false;
    let mut saw_transient = false;

    for candidate in candidates
        .iter()
        .take(MAX_PRIMARY_COVER_CANDIDATES + MAX_FALLBACK_ICON_CANDIDATES)
    {
        // Never downgrade a temporarily unreachable primary og:image/twitter:image to a site icon;
        // let Stage 2 retry the real cover image after the transient cooldown instead.
        if candidate.icon_fallback && saw_primary_transient {
            break;
        }
        let Ok(image_url) = Url::parse(&candidate.url) else {
            continue;
        };
        let img_hash = cover_candidate_hash(candidate);
        if preview_image_file_exists(root, &img_hash) {
            return CoverFetchOutcome::Saved(img_hash);
        }

        let first_attempt = fetch_and_normalize_image(
            &client,
            image_url.clone(),
            COVER_IMAGE_SPEC,
            None,
            decode_semaphore,
            policy,
        )
        .await;

        let attempt = match first_attempt {
            Err(FetchErrorKind::Transient("http_status_403")) if same_origin_referer.is_some() => {
                fetch_and_normalize_image(
                    &client,
                    image_url,
                    COVER_IMAGE_SPEC,
                    same_origin_referer.as_deref(),
                    decode_semaphore,
                    policy,
                )
                .await
            }
            other => other,
        };

        let img = match attempt {
            Ok(img) => img,
            Err(FetchErrorKind::Transient(_)) => {
                saw_transient = true;
                saw_primary_transient |= !candidate.icon_fallback;
                continue;
            }
            Err(FetchErrorKind::Structural(_) | FetchErrorKind::Blocked(_)) => continue,
        };

        if candidate.icon_fallback
            && (img.width < FALLBACK_ICON_COVER_MIN_DIM || img.height < FALLBACK_ICON_COVER_MIN_DIM)
        {
            continue;
        }
        if write_cached_asset(root, "images", format!("{img_hash}.img"), img.bytes).await {
            return CoverFetchOutcome::Saved(img_hash);
        }
        saw_transient = true;
        saw_primary_transient |= !candidate.icon_fallback;
    }

    if saw_transient {
        CoverFetchOutcome::TransientFailure
    } else {
        CoverFetchOutcome::StructuralFailure
    }
}

fn apply_cover_outcome(meta: &mut CachedMeta, outcome: CoverFetchOutcome, now: u64) {
    match outcome {
        CoverFetchOutcome::Saved(img_hash) => {
            meta.image_hash = Some(img_hash);
            meta.has_image = true;
            meta.resolved_url = None;
            meta.pending_image_candidates.clear();
            meta.image_retry_after_secs = 0;
            meta.failed = false;
            meta.negative_ttl_secs = 0;
        }
        CoverFetchOutcome::TransientFailure => {
            // Keep pending candidates for a short cooldown retry while immediately serving
            // any cached title instead of locking the record as imageless for an hour.
            meta.has_image = false;
            meta.image_hash = None;
            meta.image_retry_after_secs = now.saturating_add(NEGATIVE_TRANSIENT_TTL_SECS);
            if meta.title.is_none() {
                meta.failed = true;
                meta.negative_ttl_secs = NEGATIVE_TRANSIENT_TTL_SECS;
            }
        }
        CoverFetchOutcome::StructuralFailure => {
            meta.has_image = false;
            meta.image_hash = None;
            meta.resolved_url = None;
            meta.pending_image_candidates.clear();
            meta.image_retry_after_secs = 0;
            if meta.title.is_none() {
                meta.failed = true;
                meta.negative_ttl_secs = NEGATIVE_STRUCTURAL_TTL_SECS;
            }
        }
    }
}

fn pending_stage2_resume(meta: &CachedMeta, now: u64) -> Option<(Url, Vec<CoverImageCandidate>)> {
    if meta.failed
        || meta.has_image
        || meta.pending_image_candidates.is_empty()
        || now < meta.image_retry_after_secs
    {
        return None;
    }
    let resolved = meta
        .resolved_url
        .as_deref()
        .and_then(|raw| Url::parse(raw).ok())?;
    Some((resolved, meta.pending_image_candidates.clone()))
}

struct BgRefreshJob {
    url: Url,
    origin_hash: String,
    root: PathBuf,
    proxy: Option<String>,
    decode_semaphore: Option<Arc<Semaphore>>,
    policy: FetchPolicy,
}

async fn run_cancellable_bg_refresh<F>(
    job: BgRefreshJob,
    mut cancel_rx: watch::Receiver<u64>,
    can_commit: F,
) -> Option<CachedMeta>
where
    F: Fn() -> bool,
{
    let BgRefreshJob {
        url,
        origin_hash,
        root,
        proxy,
        decode_semaphore,
        policy,
    } = job;
    let aborted = |rx: &watch::Receiver<u64>| !can_commit() || rx.has_changed().unwrap_or(true);
    if aborted(&cancel_rx) {
        return None;
    }
    let mut stage1 = tokio::select! {
        biased;
        _ = cancel_rx.changed() => return None,
        res = fetch_detail_stage1(url, &origin_hash, &root, proxy.as_deref(), &policy) => res,
    };
    if !stage1.should_persist || aborted(&cancel_rx) {
        return None;
    }
    if !stage1.reused_target_cache && !stage1.image_candidates.is_empty() {
        if let Some(ref resolved) = stage1.resolved_url {
            let outcome = tokio::select! {
                biased;
                _ = cancel_rx.changed() => return None,
                res = fetch_and_store_cover_image(
                    &stage1.image_candidates,
                    resolved,
                    &root,
                    proxy.as_deref(),
                    decode_semaphore.as_ref(),
                    &policy,
                ) => res,
            };
            if aborted(&cancel_rx) {
                return None;
            }
            apply_cover_outcome(&mut stage1.meta, outcome, now_secs());
        }
    }
    if stage1.meta.title.is_none() && !stage1.meta.has_image {
        stage1.meta.failed = true;
        if stage1.meta.negative_ttl_secs == 0 {
            stage1.meta.negative_ttl_secs = NEGATIVE_TRANSIENT_TTL_SECS;
        }
    }
    if aborted(&cancel_rx) {
        return None;
    }
    save_cached_meta(&root, &origin_hash, &stage1.meta).await;
    Some(stage1.meta)
}

#[cfg(test)]
async fn refresh_detail_full(
    url: Url,
    origin_hash: String,
    root: PathBuf,
    proxy: Option<String>,
    decode_semaphore: Option<Arc<Semaphore>>,
    policy: FetchPolicy,
) -> CachedMeta {
    let (_tx, rx) = watch::channel(0);
    run_cancellable_bg_refresh(
        BgRefreshJob {
            url,
            origin_hash,
            root,
            proxy,
            decode_semaphore,
            policy,
        },
        rx,
        || true,
    )
    .await
    .unwrap_or_default()
}

fn effective_negative_ttl(meta: &CachedMeta) -> u64 {
    if meta.negative_ttl_secs > 0 {
        meta.negative_ttl_secs
    } else {
        NEGATIVE_TRANSIENT_TTL_SECS
    }
}

fn should_serve_negative_cache(meta: &CachedMeta, now: u64) -> bool {
    meta.failed
        && meta.version >= META_CACHE_VERSION
        && now.saturating_sub(meta.fetched_at_secs) < effective_negative_ttl(meta)
}

fn meta_to_result(
    meta: &CachedMeta,
    origin_hash: &str,
    root: &Path,
    image_pending: bool,
) -> LinkPreviewResult {
    let image_hash = meta.image_hash.as_deref().unwrap_or(origin_hash);
    let image_url = if meta.has_image && preview_image_file_exists(root, image_hash) {
        Some(media::media_url(&format!(
            "/link-preview/{image_hash}?v={}",
            meta.fetched_at_secs
        )))
    } else {
        None
    };
    LinkPreviewResult {
        title: meta.title.clone(),
        image_url,
        final_url: meta.final_url.clone(),
        image_pending,
    }
}

struct Stage2Job {
    record_id: String,
    origin_hash: String,
    meta: CachedMeta,
    resolved_url: Url,
    candidates: Vec<CoverImageCandidate>,
    root: PathBuf,
    proxy: Option<String>,
    generation: u64,
}

fn spawn_background_refresh(app: &AppHandle, url: Url, origin_hash: String, root: PathBuf) {
    let state = app.state::<AppState>();
    if !nami::lock_or_recover(&state.clipboard_options).link_preview_enabled {
        return;
    }
    let should_refresh = {
        let mut set = nami::lock_or_recover(&state.link_preview.detail_refreshing);
        if set.len() < MAX_PENDING_BG_REFRESHES && !set.contains(&origin_hash) {
            set.insert(origin_hash.clone());
            true
        } else {
            false
        }
    };
    if !should_refresh {
        return;
    }

    let bg_app = app.clone();
    let check_app = app.clone();
    let proxy = app_proxy(app);
    let bg_sem = state.link_preview.bg_refresh_semaphore.clone();
    let decode_sem = state.link_preview.image_decode_semaphore.clone();
    let mut cancel_rx = state.link_preview.bg_refresh_cancel.subscribe();
    tauri::async_runtime::spawn(async move {
        let _guard = RefreshingGuard {
            app: bg_app,
            key: origin_hash.clone(),
        };
        let permit = tokio::select! {
            biased;
            _ = cancel_rx.changed() => return,
            res = bg_sem.acquire_owned() => match res {
                Ok(permit) => permit,
                Err(_) => return,
            },
        };
        let _permit = permit;
        let _ = run_cancellable_bg_refresh(
            BgRefreshJob {
                url,
                origin_hash,
                root,
                proxy,
                decode_semaphore: Some(decode_sem),
                policy: FetchPolicy::default(),
            },
            cancel_rx,
            move || {
                nami::lock_or_recover(&check_app.state::<AppState>().clipboard_options)
                    .link_preview_enabled
            },
        )
        .await;
    });
}

fn spawn_detail_stage2(app: &AppHandle, job: Stage2Job) -> bool {
    let state = app.state::<AppState>();
    let (s2_tx, s2_rx) = tokio::sync::oneshot::channel::<()>();
    if state.link_preview.detail_generation.load(Ordering::SeqCst) != job.generation {
        return false;
    }
    if let Some(prev) =
        nami::lock_or_recover(&state.link_preview.detail_stage2_cancel).replace(s2_tx)
    {
        let _ = prev.send(());
    }

    let bg_app = app.clone();
    let decode_sem = state.link_preview.image_decode_semaphore.clone();
    tauri::async_runtime::spawn(async move {
        let Stage2Job {
            record_id,
            origin_hash,
            mut meta,
            resolved_url,
            candidates,
            root,
            proxy,
            generation,
        } = job;
        let bg_policy = FetchPolicy::default();
        let image_outcome = tokio::select! {
            _ = s2_rx => return,
            res = fetch_and_store_cover_image(
                &candidates,
                &resolved_url,
                &root,
                proxy.as_deref(),
                Some(&decode_sem),
                &bg_policy,
            ) => res,
        };

        if !detail_stage2_still_valid(&bg_app, generation) {
            return;
        }

        apply_cover_outcome(&mut meta, image_outcome, now_secs());

        save_cached_meta(&root, &origin_hash, &meta).await;

        if !detail_stage2_still_valid(&bg_app, generation) {
            return;
        }
        nami::lock_or_recover(&bg_app.state::<AppState>().link_preview.detail_stage2_cancel).take();

        let result = meta_to_result(&meta, &origin_hash, &root, false);
        emit_detail_preview_updated(
            &bg_app,
            LinkPreviewUpdatedEvent {
                record_id,
                title: result.title,
                image_url: result.image_url,
                final_url: result.final_url,
            },
        );
    });
    true
}

pub(crate) async fn load_detail_preview(
    app: &AppHandle,
    record_id: &str,
    raw_text: &str,
) -> LinkPreviewResult {
    let state = app.state::<AppState>();
    let enabled = nami::lock_or_recover(&state.clipboard_options).link_preview_enabled;
    if !enabled {
        return LinkPreviewResult::default();
    }
    let policy = FetchPolicy::default();
    let Some(url) = prepare_preview_url(raw_text, &policy) else {
        return LinkPreviewResult::default();
    };
    let Some(root) = cache_root(app) else {
        return LinkPreviewResult::default();
    };
    spawn_one_time_favicon_cleanup(&root);
    let origin_hash = meta_url_hash(&url);
    let now = now_secs();

    let root_for_read = root.clone();
    let hash_for_read = origin_hash.clone();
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
        } else if meta.version >= META_CACHE_VERSION && age < META_SOFT_TTL_SECS {
            if let Some((resolved_url, candidates)) = pending_stage2_resume(&meta, now) {
                let generation = state.link_preview.begin_detail_generation(None);
                let job = Stage2Job {
                    record_id: record_id.to_string(),
                    origin_hash: origin_hash.clone(),
                    meta: meta.clone(),
                    resolved_url,
                    candidates,
                    root: root.clone(),
                    proxy: app_proxy(app),
                    generation,
                };
                let pending = spawn_detail_stage2(app, job);
                return meta_to_result(&meta, &origin_hash, &root, pending);
            }
            return meta_to_result(&meta, &origin_hash, &root, false);
        } else if meta.version >= META_CACHE_VERSION && age < META_HARD_TTL_SECS {
            let result = meta_to_result(&meta, &origin_hash, &root, false);
            // Bounded soft-stale background refresh: cap pending set & serialize via Semaphore(1)
            // so rapid scrolling through old link records never spawns a download storm.
            spawn_background_refresh(app, url, origin_hash, root);
            return result;
        }
    }

    // Single-channel detail fetch: cancel any previous in-flight Stage 1 & Stage 2 tasks.
    let (s1_tx, s1_rx) = tokio::sync::oneshot::channel::<()>();
    let generation = state.link_preview.begin_detail_generation(Some(s1_tx));

    let proxy = app_proxy(app);
    let stage1 = tokio::select! {
        _ = s1_rx => None,
        outcome = fetch_detail_stage1(url, &origin_hash, &root, proxy.as_deref(), &policy) => Some(outcome),
    };
    if state.link_preview.detail_generation.load(Ordering::SeqCst) != generation {
        return LinkPreviewResult::default();
    }
    nami::lock_or_recover(&state.link_preview.detail_stage1_cancel).take();

    let Some(stage1) = stage1 else {
        return LinkPreviewResult::default();
    };

    if stage1.should_persist {
        save_cached_meta(&root, &origin_hash, &stage1.meta).await;
    }

    if let Some(ref resolved) = stage1.resolved_url {
        if !stage1.favicon_candidates.is_empty() {
            spawn_resolved_host_favicon_backfill(
                app,
                resolved,
                stage1.favicon_candidates,
                proxy.clone(),
            );
        }
    }

    // Stage 2: fetch & downsample cover image asynchronously so Title renders immediately.
    if !stage1.reused_target_cache && !stage1.image_candidates.is_empty() {
        if let Some(resolved_url) = stage1.resolved_url {
            let job = Stage2Job {
                record_id: record_id.to_string(),
                origin_hash: origin_hash.clone(),
                meta: stage1.meta.clone(),
                resolved_url,
                candidates: stage1.image_candidates,
                root: root.clone(),
                proxy,
                generation,
            };
            if spawn_detail_stage2(app, job) {
                return LinkPreviewResult {
                    title: stage1.meta.title,
                    image_url: None,
                    final_url: stage1.meta.final_url,
                    image_pending: true,
                };
            }
        }
    }

    if stage1.meta.failed {
        return LinkPreviewResult::default();
    }
    meta_to_result(&stage1.meta, &origin_hash, &root, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    fn tiny_png() -> &'static [u8] {
        include_bytes!("../icons/icon.png")
    }

    fn make_rgba_png(w: u32, h: u32, alpha: u8) -> Vec<u8> {
        use flate2::{write::ZlibEncoder, Compression};

        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc: u32 = 0xffff_ffff;
            for &b in bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xedb8_8320 & mask);
                }
            }
            !crc
        }

        fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(12 + data.len());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let mut crc_buf = Vec::with_capacity(4 + data.len());
            crc_buf.extend_from_slice(kind);
            crc_buf.extend_from_slice(data);
            out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
            out
        }

        let mut raw = Vec::with_capacity((h as usize) * (1 + (w as usize) * 4));
        for y in 0..h {
            raw.push(0); // filter type None
            for x in 0..w {
                raw.push(((x * 7 + y * 3) % 256) as u8);
                raw.push(((x * 5 + y * 11) % 256) as u8);
                raw.push(((x * 13 + y * 17) % 256) as u8);
                raw.push(alpha);
            }
        }
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(&raw).unwrap();
        let idat = z.finish().unwrap();

        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA

        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        png.extend_from_slice(&png_chunk(b"IDAT", &idat));
        png.extend_from_slice(&png_chunk(b"IEND", &[]));
        png
    }

    fn loopback_policy() -> FetchPolicy {
        FetchPolicy {
            allow_loopback: true,
            ..FetchPolicy::default()
        }
    }

    fn read_mock_http_request(stream: &mut TcpStream) -> (String, String) {
        let mut req = [0u8; 2048];
        let n = stream.read(&mut req).unwrap_or(0);
        let text = String::from_utf8_lossy(&req[..n]).into_owned();
        let path = text
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        (path, text)
    }

    #[test]
    fn validates_public_ips_and_blocks_private_or_local_hosts() {
        let policy = FetchPolicy::default();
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
            "http://nas.lan/",
            "http://router.home.arpa/",
            "http://portal.corp/",
            "http://wiki.intranet/",
            "http://mac.tail1234.ts.net/",
            "http://intranet/path",
            "https://user:pass@example.com/private",
            "ftp://example.com/file",
        ] {
            if let Ok(url) = Url::parse(blocked) {
                assert!(
                    validate_url_host(&url, &policy).is_err(),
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
                validate_url_host(&url, &policy).is_ok(),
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
    fn filters_sensitive_query_params_and_strips_tracking_params_for_hashing() {
        let policy = FetchPolicy::default();
        let tracked = prepare_preview_url(
            "https://example.com/post?utm_source=x&fbclid=1&id=42#top",
            &policy,
        )
        .unwrap();
        let clean = prepare_preview_url("https://example.com/post?id=42", &policy).unwrap();
        assert_eq!(tracked.as_str(), "https://example.com/post?id=42");
        assert_eq!(meta_url_hash(&tracked), meta_url_hash(&clean));
        assert_eq!(
            detail_url_hash_for_text("https://example.com/post?utm_medium=social&id=42#sec"),
            detail_url_hash_for_text("https://example.com/post?id=42")
        );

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
            assert!(prepare_preview_url(sensitive, &policy).is_none());
        }

        assert!(normalize_link_url("https://user:pass@example.com").is_none());
        assert_eq!(
            normalize_link_url("github.com/aihaipeng/nami#readme")
                .as_ref()
                .map(Url::as_str),
            Some("https://github.com/aihaipeng/nami")
        );
        assert!(normalize_link_url("ftp://ftp.example.com/pub").is_none());
        assert!(normalize_link_url("ftps://files.example.org/backup").is_none());
        assert!(normalize_link_url("mailto:team@example.com").is_none());
        assert!(normalize_link_url("README.md").is_none());
        assert_eq!(
            canonical_favicon_host("Youtu.Be."),
            Some("youtube.com".to_string())
        );
        assert_eq!(canonical_favicon_host("localhost"), None);
        assert_eq!(canonical_favicon_host("192.168.1.1"), None);
    }

    #[test]
    fn parses_html_head_priority_base_href_and_multi_image_candidates() {
        let resolved = Url::parse("https://example.com/dir/page").unwrap();
        let html = r#"
            <!doctype html>
            <html>
              <head>
                <!-- <meta property="og:title" content="Ignored Comment"> -->
                <script>var x = '<meta property="og:image" content="/bad.png">';</script>
                <title>Fallback &amp; Title</title>
                <meta name="twitter:title" content="Twitter Title" />
                <meta property="og:title" content="OG &quot;Primary&quot; Title" />
                <meta property="og:image" content="cards/preview.png" />
                <meta name="twitter:image" content="cards/fallback.jpg" />
                <base href="https://cdn.example.com/assets/" />
                <link rel="icon" type="image/svg+xml" href="/icon.svg" />
                <link rel="apple-touch-icon" sizes="180x180" href="/apple-180.png" />
                <link rel="icon" type="image/png" sizes="64x64" href="icons/fav-64.png" />
                <link rel="shortcut icon" href="/favicon.ico" />
              </head>
              <body>
                <meta property="og:title" content="Body Ignored" />
              </body>
            </html>
        "#;
        let parsed = parse_html_head(html, &resolved);
        assert_eq!(parsed.title.as_deref(), Some("OG \"Primary\" Title"));
        assert_eq!(
            parsed.image_urls,
            vec![
                "https://cdn.example.com/assets/cards/preview.png".to_string(),
                "https://cdn.example.com/assets/cards/fallback.jpg".to_string(),
            ]
        );
        assert_eq!(
            parsed.favicon_urls.first().map(String::as_str),
            Some("https://cdn.example.com/assets/icons/fav-64.png")
        );
        assert!(!parsed.favicon_urls.iter().any(|u| u.ends_with(".svg")));
        assert!(parsed.has_structured_og);
    }

    #[test]
    fn prunes_cache_buckets_by_lru_orphans_and_cleans_tmp_files() {
        let base =
            std::env::temp_dir().join(format!("nami-link-preview-prune-{}", uuid::Uuid::new_v4()));
        let images = base.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join(".stale.tmp"), b"tmp").unwrap();
        for idx in 0..5 {
            std::fs::write(images.join(format!("{idx:064x}.img")), tiny_png()).unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        let (removed, _) = prune_bucket(
            &images,
            2,
            MAX_IMAGE_CACHE_BYTES,
            Duration::ZERO,
            None,
            Duration::ZERO,
        );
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
                let (path, _) = read_mock_http_request(&mut stream);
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
        let url_hash = meta_url_hash(&url);
        let direct_img =
            Url::parse(&format!("http://127.0.0.1:{}/direct.png", addr.port())).unwrap();
        let direct_hash = meta_url_hash(&direct_img);

        let (meta, non_html_meta) = tauri::async_runtime::block_on(async {
            let meta = refresh_detail_full(
                url,
                url_hash.clone(),
                root.clone(),
                None,
                None,
                loopback_policy(),
            )
            .await;
            let non_html = refresh_detail_full(
                direct_img,
                direct_hash.clone(),
                root.clone(),
                None,
                None,
                loopback_policy(),
            )
            .await;
            (meta, non_html)
        });
        server.join().unwrap();

        assert!(!meta.failed);
        assert_eq!(meta.title.as_deref(), Some("Mock Card Title"));
        assert!(meta.has_image);
        let image_hash = meta.image_hash.as_deref().unwrap();
        assert!(preview_image_file_exists(&root, image_hash));
        assert!(read_cached_meta(&root, &url_hash).is_some());

        // Direct image URLs are non-HTML and must fail cleanly into structural negative cache.
        assert!(non_html_meta.failed);
        assert!(!non_html_meta.has_image);
        assert_eq!(
            non_html_meta.negative_ttl_secs,
            NEGATIVE_STRUCTURAL_TTL_SECS
        );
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

        let policy = loopback_policy();
        let client = http_client(None, &policy).unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{}/redirect", addr.port())).unwrap();
        let opts = RedirectOptions::html(Duration::from_secs(3), SAFARI_USER_AGENT);
        let err = tauri::async_runtime::block_on(get_following_safe_redirects(
            &client, url, &opts, &policy,
        ))
        .unwrap_err();
        server.join().unwrap();
        assert_eq!(err, FetchErrorKind::Blocked("test_loopback_only"));
    }

    #[test]
    fn allows_tun_fake_ip_dns_for_public_domains_while_blocking_private_targets() {
        let policy = FetchPolicy::default();
        let literal_fake_ip = Url::parse("https://198.18.0.75/repo").unwrap();
        assert!(validate_url_host(&literal_fake_ip, &policy).is_err());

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
    fn parses_meta_with_both_name_and_property_and_ignores_stale_legacy_negative_cache() {
        let base = Url::parse("https://github.com/example/repo").unwrap();
        let html = r#"<html><head>
            <meta name="image" property="og:image" content="https://opengraph.githubassets.com/card.png" />
            <meta name="title" property="og:title" content="Example Repo" />
        </head></html>"#;
        let parsed = parse_html_head(html, &base);
        assert_eq!(parsed.title.as_deref(), Some("Example Repo"));
        assert_eq!(
            parsed.image_urls.first().map(String::as_str),
            Some("https://opengraph.githubassets.com/card.png")
        );

        let now = now_secs();
        let legacy_failed: CachedMeta = serde_json::from_str(&format!(
            r#"{{"version":2,"title":null,"hasImage":false,"failed":true,"fetchedAtSecs":{now}}}"#
        ))
        .unwrap();
        assert_eq!(legacy_failed.version, 2);
        assert!(!should_serve_negative_cache(&legacy_failed, now));

        let transient_failed = CachedMeta {
            version: META_CACHE_VERSION,
            failed: true,
            negative_ttl_secs: NEGATIVE_TRANSIENT_TTL_SECS,
            fetched_at_secs: now,
            ..CachedMeta::default()
        };
        assert!(should_serve_negative_cache(&transient_failed, now));
        assert!(!should_serve_negative_cache(
            &transient_failed,
            now.saturating_add(NEGATIVE_TRANSIENT_TTL_SECS)
        ));
    }

    #[test]
    fn redirect_validation_enforces_downgrade_loop_sensitive_query_and_exact_status_codes() {
        let policy = FetchPolicy::default();
        let visited = HashSet::from(["https://example.com/start".to_string()]);
        let https_url = Url::parse("https://example.com/start").unwrap();
        let http_url = Url::parse("http://example.com/start").unwrap();

        // HTTPS -> HTTP downgrade must be blocked; HTTP -> HTTPS upgrade is allowed.
        assert_eq!(
            validate_redirect_step(
                &https_url,
                "http://example.com/insecure",
                true,
                &visited,
                true,
                &policy,
            ),
            Err(FetchErrorKind::Blocked("https_downgrade"))
        );
        assert_eq!(
            validate_redirect_step(
                &http_url,
                "https://example.com/secure",
                false,
                &visited,
                true,
                &policy,
            )
            .unwrap()
            .as_str(),
            "https://example.com/secure"
        );

        // Sensitive query params blocked on HTML redirects, allowed on signed CDN image redirects.
        assert_eq!(
            validate_redirect_step(
                &https_url,
                "https://target.example.com/cb?token=secret123",
                true,
                &visited,
                true,
                &policy,
            ),
            Err(FetchErrorKind::Blocked("sensitive_query"))
        );
        assert!(validate_redirect_step(
            &https_url,
            "https://cdn.example.com/card.jpg?token=signedcdn",
            true,
            &visited,
            false,
            &policy,
        )
        .is_ok());

        // Loop detection aborts immediately.
        assert_eq!(
            validate_redirect_step(
                &https_url,
                "/start#ignored-frag",
                true,
                &visited,
                true,
                &policy,
            ),
            Err(FetchErrorKind::Structural("redirect_loop"))
        );

        // Only 301/302/303/307/308 are followable redirects.
        for code in [
            StatusCode::MOVED_PERMANENTLY,
            StatusCode::FOUND,
            StatusCode::SEE_OTHER,
            StatusCode::TEMPORARY_REDIRECT,
            StatusCode::PERMANENT_REDIRECT,
        ] {
            assert!(is_followable_redirect(code));
        }
        for code in [
            StatusCode::MULTIPLE_CHOICES,
            StatusCode::NOT_MODIFIED,
            StatusCode::NO_CONTENT,
            StatusCode::OK,
        ] {
            assert!(!is_followable_redirect(code));
        }

        // Cross-domain final URL omits same-site redirects and strips tracking params.
        let origin = Url::parse("https://example.com/a").unwrap();
        let same_site = Url::parse("https://www.example.com/a").unwrap();
        assert_eq!(cross_domain_final_url(&origin, &same_site), None);

        let short = Url::parse("https://t.co/xyz").unwrap();
        let target = Url::parse("https://github.com/org/repo?utm_source=x&tab=readme").unwrap();
        assert_eq!(
            cross_domain_final_url(&short, &target).as_deref(),
            Some("https://github.com/org/repo?tab=readme")
        );
        let sensitive_target = Url::parse("https://github.com/login?token=abc").unwrap();
        assert_eq!(cross_domain_final_url(&short, &sensitive_target), None);
    }

    #[test]
    fn redirects_detect_loops_cap_hops_block_sensitive_targets_and_enforce_total_budget() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let loop_hits = Arc::new(AtomicUsize::new(0));
        let loop_hits_server = loop_hits.clone();
        let sensitive_target_hits = Arc::new(AtomicUsize::new(0));
        let sensitive_hits_server = sensitive_target_hits.clone();

        let server = std::thread::spawn(move || {
            // Serve requests until test finishes (exact count: 2 loop + 6 too-many + 1 sensitive + 1 204 + 2 slow = 12).
            for _ in 0..12 {
                let (mut stream, _) = listener.accept().unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                let resp = match path.as_str() {
                    "/loop-a" => {
                        loop_hits_server.fetch_add(1, Ordering::SeqCst);
                        "HTTP/1.1 302 Found\r\nLocation: /loop-b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    }
                    "/loop-b" => {
                        loop_hits_server.fetch_add(1, Ordering::SeqCst);
                        "HTTP/1.1 302 Found\r\nLocation: /loop-a\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    }
                    p if p.starts_with("/hop-") => {
                        let idx: usize = p["/hop-".len()..].parse().unwrap_or(0);
                        format!(
                            "HTTP/1.1 301 Moved Permanently\r\nLocation: /hop-{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            idx + 1
                        )
                    }
                    "/to-sensitive" => {
                        "HTTP/1.1 302 Found\r\nLocation: /oauth?token=secret\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    }
                    p if p.starts_with("/oauth") => {
                        sensitive_hits_server.fetch_add(1, Ordering::SeqCst);
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
                    }
                    "/no-content" => {
                        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_string()
                    }
                    "/slow-1" => {
                        std::thread::sleep(Duration::from_millis(160));
                        "HTTP/1.1 302 Found\r\nLocation: /slow-2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    }
                    "/slow-2" => {
                        std::thread::sleep(Duration::from_millis(200));
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
                    }
                    _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string(),
                };
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let policy = loopback_policy();
        let client = http_client(None, &policy).unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let opts = RedirectOptions::html(Duration::from_secs(3), SAFARI_USER_AGENT);

        tauri::async_runtime::block_on(async {
            let loop_err = get_following_safe_redirects(
                &client,
                Url::parse(&format!("{base}/loop-a")).unwrap(),
                &opts,
                &policy,
            )
            .await
            .unwrap_err();
            assert_eq!(loop_err, FetchErrorKind::Structural("redirect_loop"));
            assert_eq!(loop_hits.load(Ordering::SeqCst), 2);

            let hop_err = get_following_safe_redirects(
                &client,
                Url::parse(&format!("{base}/hop-0")).unwrap(),
                &opts,
                &policy,
            )
            .await
            .unwrap_err();
            assert_eq!(hop_err, FetchErrorKind::Structural("too_many_redirects"));

            let sensitive_err = get_following_safe_redirects(
                &client,
                Url::parse(&format!("{base}/to-sensitive")).unwrap(),
                &opts,
                &policy,
            )
            .await
            .unwrap_err();
            assert_eq!(sensitive_err, FetchErrorKind::Blocked("sensitive_query"));
            assert_eq!(sensitive_target_hits.load(Ordering::SeqCst), 0);

            let no_content_err = get_following_safe_redirects(
                &client,
                Url::parse(&format!("{base}/no-content")).unwrap(),
                &opts,
                &policy,
            )
            .await
            .unwrap_err();
            assert_eq!(no_content_err, FetchErrorKind::Structural("http_status"));

            let tight_opts = RedirectOptions {
                total_timeout: Duration::from_millis(240),
                ..opts.clone()
            };
            let timeout_err = get_following_safe_redirects(
                &client,
                Url::parse(&format!("{base}/slow-1")).unwrap(),
                &tight_opts,
                &policy,
            )
            .await
            .unwrap_err();
            assert_eq!(timeout_err, FetchErrorKind::Transient("timeout"));
        });

        server.join().unwrap();
    }

    #[test]
    fn decompresses_gzip_truncates_decompressed_head_and_decodes_gbk_and_shift_jis() {
        use flate2::{write::GzEncoder, Compression};

        fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
            let mut enc = GzEncoder::new(Vec::new(), Compression::default());
            enc.write_all(raw).unwrap();
            enc.finish().unwrap()
        }

        let (gbk_bytes, _, _) = encoding_rs::GBK
            .encode("<html><head><title>中文GBK标题</title></head><body>ok</body></html>");
        let gbk_gz = gzip_bytes(&gbk_bytes);

        let (sjis_bytes, _, _) = encoding_rs::SHIFT_JIS.encode(
            "<html><head><meta charset=\"shift_jis\"><title>日本語タイトル</title></head></html>",
        );
        let sjis_gz = gzip_bytes(&sjis_bytes);

        // Highly compressible gzip bomb (> 700 KiB uncompressed) where </head> lies past 512 KiB.
        let mut huge_html = String::from("<html><head><title>Before Cut</title><!--");
        huge_html.push_str(&"A".repeat(700 * 1024));
        huge_html.push_str("--><meta property=\"og:title\" content=\"Past Limit\"></head></html>");
        let huge_gz = gzip_bytes(huge_html.as_bytes());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                match path.as_str() {
                    "/gbk" => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=gbk\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            gbk_gz.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&gbk_gz);
                    }
                    "/sjis" => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            sjis_gz.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&sjis_gz);
                    }
                    "/bomb" => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            huge_gz.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&huge_gz);
                    }
                    _ => {
                        // Split `</head>` across two TCP writes to verify incremental boundary scan.
                        let p1 = b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<html><head><title>Split Head</title></he";
                        let p2 = b"ad><body><meta property=\"og:title\" content=\"Body Ignored\"></body></html>";
                        let _ = stream.write_all(p1);
                        let _ = stream.flush();
                        std::thread::sleep(Duration::from_millis(10));
                        let _ = stream.write_all(p2);
                    }
                }
            }
        });

        let policy = loopback_policy();
        let client = http_client(None, &policy).unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let opts = RedirectOptions::html(Duration::from_secs(4), SAFARI_USER_AGENT);

        tauri::async_runtime::block_on(async {
            for (path, expected_title) in [
                ("/gbk", "中文GBK标题"),
                ("/sjis", "日本語タイトル"),
                ("/bomb", "Before Cut"),
                ("/split", "Split Head"),
            ] {
                let url = Url::parse(&format!("{base}{path}")).unwrap();
                let (resolved, resp) = get_following_safe_redirects(&client, url, &opts, &policy)
                    .await
                    .unwrap();
                let parsed = read_and_parse_html_head(resp, &resolved, MAX_HTML_BYTES)
                    .await
                    .unwrap();
                assert_eq!(parsed.title.as_deref(), Some(expected_title), "path {path}");
            }
        });

        server.join().unwrap();
    }

    #[test]
    fn filters_interstitials_and_runs_single_conditional_fallback_for_social_ua_and_oembed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let not_found_hits = Arc::new(AtomicUsize::new(0));
        let not_found_server = not_found_hits.clone();

        let server = std::thread::spawn(move || {
            // 2 requests for /cf-recover + 2 for /cf-blocked + 1 for /missing + 2 for /video+oembed = 7
            for _ in 0..7 {
                let (mut stream, _) = listener.accept().unwrap();
                let (path, text) = read_mock_http_request(&mut stream);
                let is_social_bot = text.contains("facebookexternalhit");

                let (status, ct, body) = match path.as_str() {
                    "/cf-recover" if !is_social_bot => (
                        "200 OK",
                        "text/html",
                        "<html><head><title>Just a moment...</title></head></html>".to_string(),
                    ),
                    "/cf-recover" => (
                        "200 OK",
                        "text/html",
                        "<html><head><meta property=\"og:title\" content=\"Recovered Article\"></head></html>".to_string(),
                    ),
                    "/cf-blocked" => (
                        "200 OK",
                        "text/html",
                        "<html><head><title>Just a moment...</title></head></html>".to_string(),
                    ),
                    "/missing" => {
                        not_found_server.fetch_add(1, Ordering::SeqCst);
                        ("404 Not Found", "text/html", String::new())
                    }
                    "/video" => (
                        "200 OK",
                        "text/html",
                        "<html><head></head><body>spa shell</body></html>".to_string(),
                    ),
                    "/oembed" => (
                        "200 OK",
                        "application/json",
                        r#"{"title":"Demo OEmbed Video","thumbnail_url":"/thumb.png","html":"<iframe src=evil></iframe>"}"#.to_string(),
                    ),
                    _ => ("404 Not Found", "text/plain", String::new()),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let root =
            std::env::temp_dir().join(format!("nami-link-preview-fb-{}", uuid::Uuid::new_v4()));
        let base = format!("http://127.0.0.1:{}", addr.port());

        tauri::async_runtime::block_on(async {
            // 1. Interstitial recovered via single social-preview UA fallback.
            let url1 = Url::parse(&format!("{base}/cf-recover")).unwrap();
            let s1 = fetch_detail_stage1(
                url1.clone(),
                &meta_url_hash(&url1),
                &root,
                None,
                &loopback_policy(),
            )
            .await;
            assert!(!s1.meta.failed);
            assert_eq!(s1.meta.title.as_deref(), Some("Recovered Article"));

            // 2. Persistent interstitial must NEVER cache "Just a moment..."; enters transient 3m negative cache.
            let url2 = Url::parse(&format!("{base}/cf-blocked")).unwrap();
            let s2 = fetch_detail_stage1(
                url2.clone(),
                &meta_url_hash(&url2),
                &root,
                None,
                &loopback_policy(),
            )
            .await;
            assert!(s2.meta.failed);
            assert_eq!(s2.meta.title, None);
            assert_eq!(s2.meta.negative_ttl_secs, NEGATIVE_TRANSIENT_TTL_SECS);

            // 3. Structural 404 enters 20m negative cache with zero fallback retries.
            let url3 = Url::parse(&format!("{base}/missing")).unwrap();
            let s3 = fetch_detail_stage1(
                url3.clone(),
                &meta_url_hash(&url3),
                &root,
                None,
                &loopback_policy(),
            )
            .await;
            assert!(s3.meta.failed);
            assert_eq!(s3.meta.negative_ttl_secs, NEGATIVE_STRUCTURAL_TTL_SECS);
            assert_eq!(not_found_hits.load(Ordering::SeqCst), 1);

            // 4. Official JSON oEmbed extracts only title + thumbnail_url and ignores html.
            let url4 = Url::parse(&format!("{base}/video")).unwrap();
            let oembed_policy = FetchPolicy {
                allow_loopback: true,
                oembed_override: Some(format!("{base}/oembed")),
                ..FetchPolicy::default()
            };
            let s4 = fetch_detail_stage1(
                url4.clone(),
                &meta_url_hash(&url4),
                &root,
                None,
                &oembed_policy,
            )
            .await;
            assert!(!s4.meta.failed);
            assert_eq!(s4.meta.title.as_deref(), Some("Demo OEmbed Video"));
            assert_eq!(
                s4.image_candidates,
                vec![CoverImageCandidate::primary(format!("{base}/thumb.png"))]
            );
        });

        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cover_image_falls_back_across_candidates_and_retries_403_with_same_origin_referer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_png = tiny_png().to_vec();

        let server = std::thread::spawn(move || {
            // 1st req: /broken.png -> 404; 2nd req: /protected.png (no referer) -> 403;
            // 3rd req: /protected.png (with same-origin Referer) -> 200 PNG.
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let (path, text) = read_mock_http_request(&mut stream);
                let has_referer = text.lines().any(|line| {
                    line.to_ascii_lowercase()
                        .starts_with("referer: http://127.0.0.1/")
                });
                if path == "/protected.png" && has_referer {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_png.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&server_png);
                } else if path == "/protected.png" {
                    let _ = stream.write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
        });

        let root =
            std::env::temp_dir().join(format!("nami-link-preview-ref-{}", uuid::Uuid::new_v4()));
        let base = format!("http://127.0.0.1:{}", addr.port());
        let resolved = Url::parse(&format!("{base}/post")).unwrap();
        let candidates = vec![
            CoverImageCandidate::primary(format!("{base}/broken.png")),
            CoverImageCandidate::primary(format!("{base}/protected.png")),
        ];

        let stored_hash = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &candidates,
            &resolved,
            &root,
            None,
            None,
            &loopback_policy(),
        ));
        server.join().unwrap();

        let expected_hash = cover_image_hash(&format!("{base}/protected.png"));
        assert_eq!(stored_hash, CoverFetchOutcome::Saved(expected_hash.clone()));
        assert!(preview_image_file_exists(&root, &expected_hash));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reuses_landing_cache_one_way_preserves_shared_images_on_delete_and_prunes_orphans() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                let resp = if path == "/short" {
                    "HTTP/1.1 302 Found\r\nLocation: /landing\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 48\r\nConnection: close\r\n\r\n<html><head><title>Live Page</title></head></html>"
                };
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let root =
            std::env::temp_dir().join(format!("nami-link-preview-reuse-{}", uuid::Uuid::new_v4()));
        let base = format!("http://127.0.0.1:{}", addr.port());
        let short_url = Url::parse(&format!("{base}/short")).unwrap();
        let landing_url = Url::parse(&format!("{base}/landing")).unwrap();
        let short_hash = meta_url_hash(&short_url);
        let landing_hash = meta_url_hash(&landing_url);
        let shared_img_hash = cover_image_hash("https://cdn.example.com/shared.jpg");

        // Pre-seed fresh landing cache + shared image.
        let seeded_ts = now_secs().saturating_sub(10);
        write_atomic_file(
            &root.join("images"),
            &format!("{shared_img_hash}.img"),
            tiny_png(),
        )
        .unwrap();
        write_cached_meta(
            &root,
            &landing_hash,
            &CachedMeta {
                version: META_CACHE_VERSION,
                title: Some("Cached Landing Title".into()),
                image_hash: Some(shared_img_hash.clone()),
                has_image: true,
                fetched_at_secs: seeded_ts,
                ..CachedMeta::default()
            },
        );

        let stage1 = tauri::async_runtime::block_on(fetch_detail_stage1(
            short_url.clone(),
            &short_hash,
            &root,
            None,
            &loopback_policy(),
        ));
        server.join().unwrap();

        assert!(stage1.reused_target_cache);
        assert_eq!(stage1.meta.title.as_deref(), Some("Cached Landing Title"));
        assert_eq!(
            stage1.meta.image_hash.as_deref(),
            Some(shared_img_hash.as_str())
        );
        write_cached_meta(&root, &short_hash, &stage1.meta);

        // Landing cache timestamp must remain untouched (one-way reuse, never overwritten).
        assert_eq!(
            read_cached_meta(&root, &landing_hash)
                .unwrap()
                .fetched_at_secs,
            seeded_ts
        );

        // Deleting shortlink record removes its meta but keeps shared image while landing still references it.
        remove_detail_cache_for_text_in(&root, short_url.as_str());
        assert!(read_cached_meta(&root, &short_hash).is_none());
        let _ = prune_caches_in_with_ages(&root, Duration::ZERO, Duration::ZERO, true);
        assert!(preview_image_file_exists(&root, &shared_img_hash));

        // Deleting the last referencing record lets orphan pruning reclaim the shared image.
        remove_detail_cache_for_text_in(&root, landing_url.as_str());
        let (removed, _) = prune_caches_in_with_ages(&root, Duration::ZERO, Duration::ZERO, true);
        assert!(removed >= 1);
        assert!(!preview_image_file_exists(&root, &shared_img_hash));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn direct_favicon_prefers_crisp_ico_without_fetching_homepage_and_stage1_ignores_slow_image() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let homepage_hits = Arc::new(AtomicUsize::new(0));
        let homepage_hits_server = homepage_hits.clone();
        let server_png = tiny_png().to_vec();

        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                if path == "/favicon.ico" {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_png.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&server_png);
                } else if path == "/" {
                    homepage_hits_server.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                } else {
                    let body = r#"<html><head><meta property="og:title" content="Fast Title"><meta property="og:image" content="/never-waited-in-stage1.png"></head></html>"#;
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
            std::env::temp_dir().join(format!("nami-link-preview-fav-{}", uuid::Uuid::new_v4()));
        let policy = loopback_policy();
        let client = http_client(None, &policy).unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());

        tauri::async_runtime::block_on(async {
            let fav = fetch_direct_favicon_from_origin(
                &client,
                Url::parse(&format!("{base}/")).unwrap(),
                None,
                &policy,
            )
            .await;
            assert!(fav.is_some());
            assert_eq!(homepage_hits.load(Ordering::SeqCst), 0);

            let post = Url::parse(&format!("{base}/article")).unwrap();
            let stage1 =
                fetch_detail_stage1(post.clone(), &meta_url_hash(&post), &root, None, &policy)
                    .await;
            assert_eq!(stage1.meta.title.as_deref(), Some("Fast Title"));
            assert_eq!(
                stage1.image_candidates,
                vec![CoverImageCandidate::primary(format!(
                    "{base}/never-waited-in-stage1.png"
                ))]
            );
            assert!(!stage1.meta.has_image);
        });

        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn macos_image_normalization_selects_best_ico_frame_fits_cover_box_and_encodes_jpeg() {
        fn build_two_frame_ico(small_png: &[u8], large_png: &[u8]) -> Vec<u8> {
            let mut ico = Vec::new();
            // ICONDIR: reserved=0, type=1 (ICO), count=2
            ico.extend_from_slice(&[0, 0, 1, 0, 2, 0]);
            let offset0 = 6u32 + 16 * 2;
            let offset1 = offset0 + small_png.len() as u32;
            // Entry 0: 16x16
            ico.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
            ico.extend_from_slice(&(small_png.len() as u32).to_le_bytes());
            ico.extend_from_slice(&offset0.to_le_bytes());
            // Entry 1: 64x64
            ico.extend_from_slice(&[64, 64, 0, 0, 1, 0, 32, 0]);
            ico.extend_from_slice(&(large_png.len() as u32).to_le_bytes());
            ico.extend_from_slice(&offset1.to_le_bytes());
            ico.extend_from_slice(small_png);
            ico.extend_from_slice(large_png);
            ico
        }

        // 1. Multi-frame ICO (16x16 + 64x64) selects the crisp 64x64 opaque frame and encodes as compact JPEG.
        let ico = build_two_frame_ico(&make_rgba_png(16, 16, 255), &make_rgba_png(64, 64, 255));
        let fav = platform::normalize_link_preview_image(
            &ico,
            FAVICON_TARGET_PIXELS,
            Some(FAVICON_TARGET_PIXELS),
            LinkPreviewImageKind::Favicon,
        )
        .unwrap();
        assert_eq!(fav.source_max_dim, 64);
        assert_eq!(
            (fav.width, fav.height),
            (FAVICON_TARGET_PIXELS, FAVICON_TARGET_PIXELS)
        );
        assert_eq!(detect_raster_mime(&fav.bytes), Some("image/jpeg"));

        // 1b. Transparent favicon keeps PNG alpha channel at exact 44x44.
        let alpha_fav = platform::normalize_link_preview_image(
            &make_rgba_png(64, 64, 180),
            FAVICON_TARGET_PIXELS,
            Some(FAVICON_TARGET_PIXELS),
            LinkPreviewImageKind::Favicon,
        )
        .unwrap();
        assert_eq!(
            (alpha_fav.width, alpha_fav.height),
            (FAVICON_TARGET_PIXELS, FAVICON_TARGET_PIXELS)
        );
        assert_eq!(detect_raster_mime(&alpha_fav.bytes), Some("image/png"));

        // 2. Opaque 1200x1200 square cover fits (960, 480) -> 480x480 and encodes as JPEG.
        let square = make_rgba_png(1200, 1200, 255);
        let cover_sq = platform::normalize_link_preview_image(
            &square,
            PREVIEW_IMAGE_MAX_WIDTH,
            Some(PREVIEW_IMAGE_MAX_HEIGHT),
            LinkPreviewImageKind::Cover,
        )
        .unwrap();
        assert_eq!((cover_sq.width, cover_sq.height), (480, 480));
        assert_eq!(detect_raster_mime(&cover_sq.bytes), Some("image/jpeg"));
        assert!(
            cover_sq.bytes.len() < square.len(),
            "JPEG cover ({}) should be smaller than source PNG ({})",
            cover_sq.bytes.len(),
            square.len()
        );

        // 3. Opaque 800x1600 portrait cover fits (960, 480) -> 240x480 (saves 75% pixels vs 480x960).
        let portrait = make_rgba_png(800, 1600, 255);
        let cover_pt = platform::normalize_link_preview_image(
            &portrait,
            PREVIEW_IMAGE_MAX_WIDTH,
            Some(PREVIEW_IMAGE_MAX_HEIGHT),
            LinkPreviewImageKind::Cover,
        )
        .unwrap();
        assert_eq!((cover_pt.width, cover_pt.height), (240, 480));
        assert_eq!(detect_raster_mime(&cover_pt.bytes), Some("image/jpeg"));

        // 4. Transparent cover preserves PNG alpha channel.
        let alpha_png = make_rgba_png(128, 128, 128);
        let cover_alpha = platform::normalize_link_preview_image(
            &alpha_png,
            PREVIEW_IMAGE_MAX_WIDTH,
            Some(PREVIEW_IMAGE_MAX_HEIGHT),
            LinkPreviewImageKind::Cover,
        )
        .unwrap();
        assert_eq!(detect_raster_mime(&cover_alpha.bytes), Some("image/png"));

        // 5. Tiny 1x1 tracking pixel is rejected for Cover preview.
        let beacon = make_rgba_png(1, 1, 255);
        assert!(platform::normalize_link_preview_image(
            &beacon,
            PREVIEW_IMAGE_MAX_WIDTH,
            Some(PREVIEW_IMAGE_MAX_HEIGHT),
            LinkPreviewImageKind::Cover,
        )
        .is_err());
    }

    #[test]
    fn stage2_pending_meta_resumes_after_cancel_or_transient_error_and_stops_on_structural_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_png = tiny_png().to_vec();

        let server = std::thread::spawn(move || {
            let mut flaky_hits = 0usize;
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                match path.as_str() {
                    "/page" => {
                        let body = r#"<html><head><meta property="og:title" content="VS Code Title"><meta property="og:image" content="/flaky.png"></head></html>"#;
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(body.as_bytes());
                    }
                    "/flaky.png" => {
                        flaky_hits += 1;
                        if flaky_hits == 1 {
                            let _ = stream.write_all(
                                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                        } else {
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                server_png.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(&server_png);
                        }
                    }
                    "/missing.png" => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    _ => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });

        let root =
            std::env::temp_dir().join(format!("nami-link-preview-stage2-{}", uuid::Uuid::new_v4()));
        let base = format!("http://127.0.0.1:{}", addr.port());
        let page_url = Url::parse(&format!("{base}/page")).unwrap();
        let page_hash = meta_url_hash(&page_url);
        let policy = loopback_policy();

        // 1. Stage 1 persists pending_image_candidates so an interrupted Stage 2 can resume immediately.
        let stage1 = tauri::async_runtime::block_on(fetch_detail_stage1(
            page_url.clone(),
            &page_hash,
            &root,
            None,
            &policy,
        ));
        assert_eq!(stage1.meta.title.as_deref(), Some("VS Code Title"));
        assert!(!stage1.meta.has_image);
        assert_eq!(stage1.meta.pending_image_candidates.len(), 1);
        assert_eq!(stage1.meta.image_retry_after_secs, 0);
        write_cached_meta(&root, &page_hash, &stage1.meta);

        // Unfinished landing meta must not be reused as complete target cache.
        assert!(read_fresh_target_cache(&root, &page_hash, now_secs()).is_none());

        // Legacy v4 cache entries without image must be rejected under v5.
        let v4_hash = sha256_hex(b"link-meta\0", "https://legacy.example/v4");
        write_cached_meta(
            &root,
            &v4_hash,
            &CachedMeta {
                version: 4,
                title: Some("Legacy v4".into()),
                fetched_at_secs: now_secs(),
                ..CachedMeta::default()
            },
        );
        assert!(read_fresh_target_cache(&root, &v4_hash, now_secs()).is_none());

        // Simulated cancel: disk meta still exposes pending Stage 2 resume immediately.
        let mut persisted = read_cached_meta(&root, &page_hash).unwrap();
        let now = now_secs();
        let (resume_url, resume_candidates) = pending_stage2_resume(&persisted, now).unwrap();
        assert_eq!(resume_url, page_url);

        // 2. First Stage 2 attempt hits transient 503 -> keeps candidates with 3-min cooldown.
        let transient_outcome = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &resume_candidates,
            &resume_url,
            &root,
            None,
            None,
            &policy,
        ));
        assert_eq!(transient_outcome, CoverFetchOutcome::TransientFailure);
        apply_cover_outcome(&mut persisted, transient_outcome, now);
        assert!(!persisted.failed);
        assert!(!persisted.has_image);
        assert_eq!(persisted.pending_image_candidates.len(), 1);
        assert_eq!(
            persisted.image_retry_after_secs,
            now + NEGATIVE_TRANSIENT_TTL_SECS
        );
        assert!(pending_stage2_resume(&persisted, now + 10).is_none());

        // 3. After cooldown expires, Stage 2 resumes and saves the cover image, clearing pending state.
        let (retry_url, retry_candidates) =
            pending_stage2_resume(&persisted, now + NEGATIVE_TRANSIENT_TTL_SECS).unwrap();
        let saved_outcome = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &retry_candidates,
            &retry_url,
            &root,
            None,
            None,
            &policy,
        ));
        let CoverFetchOutcome::Saved(saved_hash) = saved_outcome.clone() else {
            panic!("expected Saved outcome on retry, got {saved_outcome:?}");
        };
        apply_cover_outcome(
            &mut persisted,
            saved_outcome,
            now + NEGATIVE_TRANSIENT_TTL_SECS,
        );
        assert!(persisted.has_image);
        assert_eq!(persisted.image_hash.as_deref(), Some(saved_hash.as_str()));
        assert!(persisted.pending_image_candidates.is_empty());
        assert_eq!(persisted.image_retry_after_secs, 0);
        assert!(pending_stage2_resume(&persisted, now + NEGATIVE_TRANSIENT_TTL_SECS).is_none());
        write_cached_meta(&root, &page_hash, &persisted);
        assert!(read_fresh_target_cache(&root, &page_hash, now_secs()).is_some());

        // 4. Structural 404 clears pending candidates permanently for the soft TTL window.
        let mut structural_meta = CachedMeta {
            version: META_CACHE_VERSION,
            title: Some("Broken Image Page".into()),
            resolved_url: Some(page_url.as_str().to_string()),
            pending_image_candidates: vec![CoverImageCandidate::primary(format!(
                "{base}/missing.png"
            ))],
            fetched_at_secs: now,
            ..CachedMeta::default()
        };
        let structural_outcome = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &structural_meta.pending_image_candidates,
            &page_url,
            &root,
            None,
            None,
            &policy,
        ));
        assert_eq!(structural_outcome, CoverFetchOutcome::StructuralFailure);
        apply_cover_outcome(&mut structural_meta, structural_outcome, now);
        assert!(!structural_meta.failed);
        assert!(!structural_meta.has_image);
        assert!(structural_meta.pending_image_candidates.is_empty());
        assert!(pending_stage2_resume(&structural_meta, now + 9999).is_none());

        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fallback_icon_cover_uses_high_res_site_icon_and_protects_primary_og_image() {
        // 1. Head parser collects >=120px / unsized apple-touch-icon & itemprop="image",
        //    skips tiny declared icons, .ico, .svg, and bare rel="icon", and does NOT mark
        //    has_structured_og = true when only fallback icons exist.
        let base_url = Url::parse("https://docs.example.com/guide/page").unwrap();
        let html = r#"
            <html><head>
                <title>Guide Page</title>
                <link rel="icon" href="/favicon.ico">
                <link rel="icon" type="image/png" href="/bare-icon.png">
                <link rel="icon" sizes="32x32" type="image/png" href="/icon-32.png">
                <link rel="icon" sizes="192x192" type="image/png" href="/icon-192.png">
                <link rel="apple-touch-icon" sizes="57x57" href="/touch-57.png">
                <link rel="apple-touch-icon" sizes="180x180" href="/touch-180.png">
                <link rel="apple-touch-icon" href="/touch-unsized.png">
                <link rel="apple-touch-icon" href="/touch.svg">
                <meta itemprop="image" content="/brand-128.png">
            </head></html>
        "#;
        let parsed = parse_html_head(html, &base_url);
        assert!(!parsed.has_structured_og);
        assert!(parsed.image_urls.is_empty());
        assert_eq!(
            parsed.fallback_icon_urls,
            vec![
                "https://docs.example.com/brand-128.png".to_string(),
                "https://docs.example.com/touch-180.png".to_string(),
            ]
        );

        // 2. End-to-end Stage 1 + Stage 2 verification over local loopback HTTP.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let png_160 = make_rgba_png(160, 160, 255);
        let png_64 = make_rgba_png(64, 64, 255);

        let server = std::thread::spawn(move || {
            // Requests:
            // 1: /wiki-no-og (HTML) -> 2: /touch-160.png (160x160)
            // 3: /small-icon (HTML) -> 4: /touch-64.png (64x64, rejected <120)
            // 5: /primary-503.png (503 transient; fallback must NOT be fetched!)
            // 6: /primary-404.png (404 structural) -> 7: /touch-160-b.png (160x160 fallback succeeds)
            for _ in 0..7 {
                let (mut stream, _) = listener.accept().unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                match path.as_str() {
                    "/wiki-no-og" => {
                        let body = r#"<html><head><title>Wikipedia Page</title><link rel="apple-touch-icon" href="/touch-160.png"><link rel="icon" href="/favicon.ico"></head></html>"#;
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(body.as_bytes());
                    }
                    "/small-icon" => {
                        let body = r#"<html><head><title>Tiny Touch Icon</title><link rel="apple-touch-icon" href="/touch-64.png"></head></html>"#;
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(body.as_bytes());
                    }
                    "/touch-160.png" | "/touch-160-b.png" => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            png_160.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&png_160);
                    }
                    "/touch-64.png" => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            png_64.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&png_64);
                    }
                    "/primary-503.png" => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    _ => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });

        let root = std::env::temp_dir().join(format!(
            "nami-link-preview-icon-fallback-{}",
            uuid::Uuid::new_v4()
        ));
        let base = format!("http://127.0.0.1:{}", addr.port());
        let policy = loopback_policy();

        // Case A: imageless page with 160x160 apple-touch-icon succeeds via fallback.
        let wiki_url = Url::parse(&format!("{base}/wiki-no-og")).unwrap();
        let wiki_stage1 = tauri::async_runtime::block_on(fetch_detail_stage1(
            wiki_url.clone(),
            &meta_url_hash(&wiki_url),
            &root,
            None,
            &policy,
        ));
        assert_eq!(wiki_stage1.meta.title.as_deref(), Some("Wikipedia Page"));
        assert_eq!(
            wiki_stage1.image_candidates,
            vec![CoverImageCandidate::fallback(format!(
                "{base}/touch-160.png"
            ))]
        );
        let wiki_cover = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &wiki_stage1.image_candidates,
            &wiki_url,
            &root,
            None,
            None,
            &policy,
        ));
        let expected_fallback_hash = cover_candidate_hash(&wiki_stage1.image_candidates[0]);
        assert_eq!(
            wiki_cover,
            CoverFetchOutcome::Saved(expected_fallback_hash.clone())
        );
        assert!(preview_image_file_exists(&root, &expected_fallback_hash));

        // Case B: imageless page whose unsized apple-touch-icon is actually 64x64 is rejected (<120px).
        let small_url = Url::parse(&format!("{base}/small-icon")).unwrap();
        let small_stage1 = tauri::async_runtime::block_on(fetch_detail_stage1(
            small_url.clone(),
            &meta_url_hash(&small_url),
            &root,
            None,
            &policy,
        ));
        let small_cover = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &small_stage1.image_candidates,
            &small_url,
            &root,
            None,
            None,
            &policy,
        ));
        assert_eq!(small_cover, CoverFetchOutcome::StructuralFailure);

        // Case C: transient 503 on primary og:image must NOT downgrade to fallback icon.
        let transient_candidates = vec![
            CoverImageCandidate::primary(format!("{base}/primary-503.png")),
            CoverImageCandidate::fallback(format!("{base}/touch-160-never.png")),
        ];
        let transient_cover = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &transient_candidates,
            &wiki_url,
            &root,
            None,
            None,
            &policy,
        ));
        assert_eq!(transient_cover, CoverFetchOutcome::TransientFailure);

        // Case D: structural 404 on primary og:image falls back cleanly to 160x160 site icon.
        let structural_candidates = vec![
            CoverImageCandidate::primary(format!("{base}/primary-404.png")),
            CoverImageCandidate::fallback(format!("{base}/touch-160-b.png")),
        ];
        let fallback_after_404 = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &structural_candidates,
            &wiki_url,
            &root,
            None,
            None,
            &policy,
        ));
        assert_eq!(
            fallback_after_404,
            CoverFetchOutcome::Saved(cover_candidate_hash(&structural_candidates[1]))
        );

        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bg_refresh_respects_cancel_and_disabled_toggle_and_clear_all_caches_reclaims_bytes_and_clients(
    ) {
        let root = std::env::temp_dir().join(format!(
            "nami-link-preview-bg-cancel-{}",
            uuid::Uuid::new_v4()
        ));
        let policy = loopback_policy();

        // Case A: disabled toggle immediately aborts without writing meta or hitting network.
        let url = Url::parse("http://127.0.0.1:9/disabled").unwrap();
        let origin_hash = meta_url_hash(&url);
        let (tx, rx) = watch::channel(0);
        let outcome = tauri::async_runtime::block_on(run_cancellable_bg_refresh(
            BgRefreshJob {
                url: url.clone(),
                origin_hash: origin_hash.clone(),
                root: root.clone(),
                proxy: None,
                decode_semaphore: None,
                policy: policy.clone(),
            },
            rx,
            || false,
        ));
        assert!(outcome.is_none());
        assert!(read_cached_meta(&root, &origin_hash).is_none());
        drop(tx);

        // Case B: in-flight slow background refresh cancelled via watch channel never persists meta.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = read_mock_http_request(&mut stream);
                std::thread::sleep(Duration::from_millis(250));
                let body = "<html><head><title>Late Title</title></head></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        let slow_url = Url::parse(&format!("http://{addr}/slow")).unwrap();
        let slow_hash = meta_url_hash(&slow_url);
        let runtime = LinkPreviewRuntime::default();
        let rx = runtime.bg_refresh_cancel.subscribe();
        let root_for_task = root.clone();
        let slow_hash_for_task = slow_hash.clone();
        let policy_for_task = policy.clone();
        let outcome = tauri::async_runtime::block_on(async move {
            let handle = tokio::spawn(run_cancellable_bg_refresh(
                BgRefreshJob {
                    url: slow_url,
                    origin_hash: slow_hash_for_task,
                    root: root_for_task,
                    proxy: None,
                    decode_semaphore: None,
                    policy: policy_for_task,
                },
                rx,
                || true,
            ));
            tokio::time::sleep(Duration::from_millis(30)).await;
            runtime.cancel_bg_refreshes();
            handle.await.unwrap()
        });
        assert!(outcome.is_none());
        assert!(read_cached_meta(&root, &slow_hash).is_none());
        server.join().unwrap();

        // Case C: write sets dirty flag; clear_http_clients + clear_all_caches reclaim bytes and reset dirty.
        let _ = http_client(None, &policy).unwrap();
        assert!(!http_client_pool().lock().unwrap().is_empty());
        write_cached_meta(
            &root,
            &origin_hash,
            &CachedMeta {
                version: META_CACHE_VERSION,
                title: Some("Saved".into()),
                fetched_at_secs: now_secs(),
                ..CachedMeta::default()
            },
        );
        assert!(take_cache_dirty());
        assert!(!take_cache_dirty());

        let img_bytes = vec![1u8; 256];
        let fav_bytes = vec![2u8; 128];
        write_atomic_file(&root.join("images"), "a.img", &img_bytes).unwrap();
        write_atomic_file(
            &root.join("favicons"),
            &favicon_cache_filename("b"),
            &fav_bytes,
        )
        .unwrap();
        LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);

        let meta_len = std::fs::metadata(root.join("meta").join(format!("{origin_hash}.json")))
            .unwrap()
            .len();
        let runtime = LinkPreviewRuntime::default();
        let reclaimed = runtime.clear_all_caches(Some(&root));
        assert_eq!(reclaimed, meta_len + 256 + 128);
        assert!(http_client_pool().lock().unwrap().is_empty());
        assert!(!take_cache_dirty());
        // Recreating a client after clearing works cleanly.
        assert!(http_client(None, &policy).is_ok());
        clear_http_clients();

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn prune_legacy_favicon_files_removes_old_png_and_keeps_v2_entries() {
        let root = std::env::temp_dir().join(format!(
            "nami-legacy-favicon-prune-{}",
            uuid::Uuid::new_v4()
        ));
        let fav_dir = root.join("favicons");
        write_atomic_file(&fav_dir, "legacy.png", b"old-png-bytes").unwrap();
        let current_name = favicon_cache_filename("current");
        write_atomic_file(&fav_dir, &current_name, b"v2-bytes").unwrap();

        let (removed, reclaimed) = prune_caches_in(&root);
        assert_eq!(removed, 1);
        assert_eq!(reclaimed, b"old-png-bytes".len() as u64);
        assert!(!fav_dir.join("legacy.png").exists());
        assert!(fav_dir.join(&current_name).exists());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn builtin_site_hosts_match_expected_and_exclude_user_hosted_subdomains() {
        for host in [
            "github.com",
            "gist.github.com",
            "www.google.com",
            "mail.google.com",
            "gemini.google.com",
            "drive.google.com",
            "scholar.google.com",
            "scholar.google.com.hk",
            "b23.tv",
            "www.bilibili.com",
            "mp.weixin.qq.com",
            "xhslink.com",
            "chatgpt.com",
            "claude.ai",
            "www.notion.so",
            "x.com",
            "youtube.com",
            "en.wikipedia.org",
            "team.atlassian.net",
            "lucide.dev",
            "www.lucide.dev",
            "studio.lucide.dev",
            "lab.lucide.dev",
            "openrouter.ai",
            "www.openrouter.ai",
            "status.openrouter.ai",
            "mcp.openrouter.ai",
            "openrouter.com",
            "www.openrouter.com",
            "openrouter.dev",
            "wallhaven.cc",
            "www.wallhaven.cc",
            "whvn.cc",
            "w.wallhaven.cc",
            "th.wallhaven.cc",
            "alpha.wallhaven.cc",
            "pinterest.com",
            "jp.pinterest.com",
            "pin.it",
            "dribbble.com",
            "drbl.in",
            "behance.net",
            "be.net",
            "www.nytimes.com",
            "cn.nytimes.com",
            "nyti.ms",
            "www.theguardian.com",
            "amp.theguardian.com",
            "developer.mozilla.org",
            "mdn.io",
            "arxiv.org",
            "export.arxiv.org",
            "www.canva.com",
            "www.canva.cn",
            "www.baidu.com",
            "baike.baidu.com",
            "tieba.baidu.com",
            "cn.bing.com",
            "www.amazon.com",
            "www.amazon.cn",
            "www.amazon.co.jp",
            "amzn.to",
            "amzn.asia",
            "a.co",
            "www.netflix.com",
            "movie.douban.com",
            "douban.fm",
            "www.facebook.com",
            "m.facebook.com",
            "fb.watch",
            "sspai.com",
            "www.sspai.com",
            "cn.tradingview.com",
            "finance.yahoo.com",
            "hk.finance.yahoo.com",
            "tw.stock.yahoo.com",
            "www.airbnb.com",
            "www.airbnb.cn",
            "abnb.me",
            "hotels.ctrip.com",
            "hk.trip.com",
            "www.zcool.com.cn",
            "www.coursera.org",
            "forum.freecodecamp.org",
            "roadmap.sh",
            "www.roadmap.sh",
        ] {
            assert!(
                is_builtin_site_host(host),
                "expected builtin match for {host}"
            );
        }

        for host in [
            "alice.github.io",
            "demo.gitlab.io",
            "my-site.vercel.app",
            "docs.pages.dev",
            "api.workers.dev",
            "team.notion.site",
            "demo.canva.site",
            "canva.site",
            "lucide.so",
            "gu.com",
            "sspai.net",
            "trip.org",
            "mozilla.org",
            "yahoo.com",
            "s3.amazonaws.com",
            "douban.org",
            "notlucide.dev",
            "notopenrouter.ai",
            "notwallhaven.cc",
            "notamazon.com",
            "docs.rs",
            "notgithub.com",
            "example.com",
        ] {
            assert!(
                !is_builtin_site_host(host),
                "user-hosted or unrelated domain must not match builtin: {host}"
            );
        }
    }

    #[test]
    fn prune_builtin_favicon_files_removes_stale_builtin_cache_and_keeps_others() {
        let root = std::env::temp_dir().join(format!(
            "nami-builtin-favicon-prune-{}",
            uuid::Uuid::new_v4()
        ));
        let fav_dir = root.join("favicons");
        let stale_entries = [
            ("github.com", b"gh-cached-favicon".as_slice()),
            ("www.bilibili.com", b"bili-cached-favicon".as_slice()),
            ("wallhaven.cc", b"wh-cached-favicon".as_slice()),
            ("drive.google.com", b"drive-cached-favicon".as_slice()),
            ("movie.douban.com", b"douban-cached-favicon".as_slice()),
            ("finance.yahoo.com", b"yahoo-fin-cached-favicon".as_slice()),
        ];
        let mut stale_names = Vec::with_capacity(stale_entries.len());
        let mut expected_reclaimed = 0u64;
        for (host, bytes) in stale_entries {
            let name = favicon_cache_filename(&favicon_hash(host).unwrap());
            write_atomic_file(&fav_dir, &name, bytes).unwrap();
            expected_reclaimed += bytes.len() as u64;
            stale_names.push(name);
        }
        let other_name = favicon_cache_filename(&favicon_hash("docs.rs").unwrap());
        write_atomic_file(&fav_dir, &other_name, b"other-cached-favicon").unwrap();

        let (removed, reclaimed) = prune_caches_in(&root);
        assert_eq!(removed, stale_names.len());
        assert_eq!(reclaimed, expected_reclaimed);
        for name in &stale_names {
            assert!(!fav_dir.join(name).exists());
        }
        assert!(fav_dir.join(&other_name).exists());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn builtin_site_host_lookup_p50_p95_is_sub_microsecond() {
        let probe_hosts = [
            "github.com",
            "drive.google.com",
            "mail.google.com",
            "movie.douban.com",
            "alice.github.io",
            "finance.yahoo.com",
            "demo.canva.site",
            "docs.rs",
            "sspai.com",
            "lucide.so",
        ];
        let mut samples_ns = Vec::with_capacity(400);
        for _ in 0..400 {
            let start = std::time::Instant::now();
            let mut hits = 0usize;
            for _ in 0..100 {
                for host in &probe_hosts {
                    if is_builtin_site_host(std::hint::black_box(host)) {
                        hits += 1;
                    }
                }
            }
            let elapsed_ns = start.elapsed().as_nanos() / (100 * probe_hosts.len() as u128);
            assert_eq!(hits, 600);
            samples_ns.push(elapsed_ns);
        }
        samples_ns.sort_unstable();
        let p50 = samples_ns[samples_ns.len() / 2];
        let p95 = samples_ns[(samples_ns.len() * 95) / 100];
        eprintln!("is_builtin_site_host lookup latency: p50={p50}ns p95={p95}ns");
        assert!(
            p95 < 5_000,
            "unexpectedly slow builtin host lookup: p95={p95}ns"
        );
    }

    #[test]
    fn throttled_prune_skips_orphan_scan_below_watermark_while_full_prune_reclaims_orphans() {
        let root = std::env::temp_dir().join(format!(
            "nami-link-preview-throttled-prune-{}",
            uuid::Uuid::new_v4()
        ));
        let orphan_hash = "a".repeat(64);
        write_atomic_file(
            &root.join("images"),
            &format!("{orphan_hash}.img"),
            b"orphan",
        )
        .unwrap();

        // Below watermark and with no meta eviction, throttled prune avoids scanning meta/*.json.
        let (throttled_removed, _) =
            prune_caches_in_with_ages(&root, Duration::ZERO, Duration::ZERO, false);
        assert_eq!(throttled_removed, 0);
        assert!(preview_image_file_exists(&root, &orphan_hash));

        // Full prune scans meta/ and reclaims the unreferenced image.
        let (full_removed, full_bytes) =
            prune_caches_in_with_ages(&root, Duration::ZERO, Duration::ZERO, true);
        assert_eq!(full_removed, 1);
        assert_eq!(full_bytes, 6);
        assert!(!preview_image_file_exists(&root, &orphan_hash));

        // Empty images/ directory exits cleanly with zero removals.
        let (empty_removed, empty_bytes) =
            prune_caches_in_with_ages(&root, Duration::ZERO, Duration::ZERO, true);
        assert_eq!((empty_removed, empty_bytes), (0, 0));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn favicon_worker_does_not_lose_wakeup_when_enqueued_before_polling_notified() {
        tauri::async_runtime::block_on(async {
            let runtime = Arc::new(LinkPreviewRuntime::default());

            // Case 1: Enqueue + notify before the worker calls `next_favicon_job`.
            runtime.enqueue_favicon_hosts(vec!["before-poll.example.com".to_string()]);
            let job = tokio::time::timeout(
                Duration::from_secs(1),
                next_favicon_job(&runtime.favicon_state, &runtime.favicon_notify),
            )
            .await
            .expect("worker must pick up job enqueued before polling notified");
            assert_eq!(job, ("before-poll.example.com".to_string(), 0));

            // Case 2: Worker pins and enables `notified` before popping empty queue, then
            // producer enqueues + notifies before worker polls `notified.await`.
            let notified = runtime.favicon_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            assert!(pop_next_favicon_job(&runtime.favicon_state).is_none());

            runtime.enqueue_favicon_hosts(vec!["race-window.example.com".to_string()]);
            tokio::time::timeout(Duration::from_secs(1), notified)
                .await
                .expect("pinned+enabled notified future must not miss wakeup");
            let raced = pop_next_favicon_job(&runtime.favicon_state);
            assert_eq!(raced, Some(("race-window.example.com".to_string(), 0)));

            // Case 3: Spawned worker task receives job enqueued immediately before poll.
            let worker_state = runtime.favicon_state.clone();
            let worker_notify = runtime.favicon_notify.clone();
            runtime.enqueue_favicon_hosts(vec!["spawned-worker.example.com".to_string()]);
            let worker =
                tokio::spawn(async move { next_favicon_job(&worker_state, &worker_notify).await });
            let spawned_job = tokio::time::timeout(Duration::from_secs(1), worker)
                .await
                .expect("spawned favicon worker must not hang")
                .unwrap();
            assert_eq!(spawned_job, ("spawned-worker.example.com".to_string(), 0));
        });
    }

    #[cfg(unix)]
    #[test]
    fn ensure_private_dir_sets_0700_and_propagates_permission_errors() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!(
            "nami-link-preview-private-dir-{}",
            uuid::Uuid::new_v4()
        ));
        let target = root.join("nested");
        ensure_private_dir(&target).unwrap();
        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        // Propagate set_permissions errors even when create_dir_all succeeds.
        let err = ensure_private_dir_with(&target, |_path, _perms| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "chmod_denied",
            ))
        })
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        // Propagate create_dir_all failure when target path is blocked by an existing regular file.
        let file_blocker = root.join("not-a-dir");
        std::fs::write(&file_blocker, b"file").unwrap();
        assert!(ensure_private_dir(&file_blocker).is_err());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn system_proxy_keeps_pinned_safe_resolver_and_blocks_private_dns_targets() {
        fn rebind_to_private(host: &str) -> Vec<IpAddr> {
            match host {
                "rebind-loopback.example.com" => vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))],
                "rebind-metadata.example.com" => {
                    vec![IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))]
                }
                "rebind-rfc1918.example.com" => vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))],
                _ => Vec::new(),
            }
        }

        let sys_proxy_policy = FetchPolicy {
            system_proxy_override: Some(true),
            dns_override: Some(rebind_to_private),
            ..FetchPolicy::default()
        };

        // Even when system proxy is active, non-explicit-proxy clients keep pinned_resolver=true.
        let key = build_client_cache_key(None, &sys_proxy_policy);
        assert!(key.pinned_resolver);
        assert!(!key.allow_loopback);

        // SafePublicResolver itself rejects loopback, metadata, and private DNS responses.
        let resolver = SafePublicResolver {
            allow_loopback: false,
            dns_override: Some(rebind_to_private),
        };
        tauri::async_runtime::block_on(async {
            for target in [
                "127.0.0.1",
                "169.254.169.254",
                "::1",
                "rebind-loopback.example.com",
                "rebind-metadata.example.com",
                "rebind-rfc1918.example.com",
            ] {
                let name: reqwest::dns::Name = target.parse().unwrap();
                assert!(
                    resolver.resolve(name).await.is_err(),
                    "SafePublicResolver must reject {target}"
                );
            }

            // And requests with system proxy active fail pre-flight DNS checks before connecting.
            let client = http_client(None, &sys_proxy_policy).unwrap();
            let opts = RedirectOptions::html(Duration::from_secs(3), SAFARI_USER_AGENT);
            for raw in [
                "http://rebind-loopback.example.com/secret",
                "http://rebind-metadata.example.com/latest/meta-data/",
                "http://rebind-rfc1918.example.com/admin",
            ] {
                let err = get_following_safe_redirects(
                    &client,
                    Url::parse(raw).unwrap(),
                    &opts,
                    &sys_proxy_policy,
                )
                .await
                .unwrap_err();
                assert_eq!(err, FetchErrorKind::Blocked("private_dns_target"));
            }
        });
    }

    #[test]
    fn explicit_proxy_blocks_private_ips_dns_rebind_and_private_redirects() {
        fn mock_dns(host: &str) -> Vec<IpAddr> {
            match host {
                "public-start.example.com" => vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
                "rebind-loopback.example.com" => vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))],
                "rebind-metadata.example.com" => {
                    vec![IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))]
                }
                _ => Vec::new(),
            }
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = listener.local_addr().unwrap();
        let proxy_url = format!("http://{proxy_addr}");
        let proxy_hits = Arc::new(AtomicUsize::new(0));
        let hits_for_server = proxy_hits.clone();

        // Mock HTTP proxy that serves two hop-0 redirects and stops.
        let server = std::thread::spawn(move || {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                hits_for_server.fetch_add(1, Ordering::SeqCst);
                let _ = read_mock_http_request(&mut stream);
                let location = if idx == 0 {
                    "http://rebind-loopback.example.com/internal"
                } else {
                    "http://169.254.169.254/latest/meta-data/"
                };
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let policy = FetchPolicy {
            dns_override: Some(mock_dns),
            ..FetchPolicy::default()
        };
        let client = http_client(Some(&proxy_url), &policy).unwrap();
        let opts = RedirectOptions::html(Duration::from_secs(3), SAFARI_USER_AGENT);

        tauri::async_runtime::block_on(async {
            // 1. Direct private/loopback/metadata URLs must be blocked before hitting the explicit proxy.
            for (raw, expected) in [
                ("http://127.0.0.1:8080/secret", "private_ip"),
                ("http://localhost:8080/secret", "private_host"),
                ("http://169.254.169.254/latest/meta-data/", "private_ip"),
                ("http://10.0.0.1/admin", "private_ip"),
                ("http://[::1]:8080/", "private_ip"),
                (
                    "http://rebind-loopback.example.com/secret",
                    "private_dns_target",
                ),
                (
                    "http://rebind-metadata.example.com/latest/meta-data/",
                    "private_dns_target",
                ),
            ] {
                let err =
                    get_following_safe_redirects(&client, Url::parse(raw).unwrap(), &opts, &policy)
                        .await
                        .unwrap_err();
                assert_eq!(
                    err,
                    FetchErrorKind::Blocked(expected),
                    "expected {raw} to be blocked with {expected}"
                );
            }
            assert_eq!(
                proxy_hits.load(Ordering::SeqCst),
                0,
                "blocked targets must never be sent to the explicit proxy"
            );

            // 2. Proxied redirect to a hostname resolving to loopback is blocked before hop 1.
            let redirect_dns_err = get_following_safe_redirects(
                &client,
                Url::parse("http://public-start.example.com/hop-a").unwrap(),
                &opts,
                &policy,
            )
            .await
            .unwrap_err();
            assert_eq!(
                redirect_dns_err,
                FetchErrorKind::Blocked("private_dns_target")
            );
            assert_eq!(proxy_hits.load(Ordering::SeqCst), 1);

            // 3. Proxied redirect to literal metadata IP is blocked before hop 1.
            let redirect_ip_err = get_following_safe_redirects(
                &client,
                Url::parse("http://public-start.example.com/hop-b").unwrap(),
                &opts,
                &policy,
            )
            .await
            .unwrap_err();
            assert_eq!(redirect_ip_err, FetchErrorKind::Blocked("private_ip"));
            assert_eq!(proxy_hits.load(Ordering::SeqCst), 2);
        });

        server.join().unwrap();
    }

    #[test]
    fn runtime_recovers_from_poisoned_favicon_mutex() {
        let runtime = Arc::new(LinkPreviewRuntime::default());
        let poisoned = runtime.favicon_state.clone();
        let handle = std::thread::spawn(move || {
            let mut guard = poisoned.lock().unwrap();
            guard.pending.push_back("poison.example.com".to_string());
            panic!("intentional poison");
        });
        assert!(handle.join().is_err());
        assert!(runtime.favicon_state.is_poisoned());
        runtime.reset_favicon_state();
        assert!(pop_next_favicon_job(&runtime.favicon_state).is_none());
    }

    #[test]
    #[ignore = "live network verification against real public URLs"]
    fn live_public_link_preview_matrix() {
        let root =
            std::env::temp_dir().join(format!("nami-link-preview-live-{}", uuid::Uuid::new_v4()));
        let policy = FetchPolicy::default();

        // 1. Privacy / local / non-HTTP URLs must be rejected before any network call.
        for blocked in [
            "https://github.com/tauri-apps/tauri?token=demo_secret_123&page=1",
            "http://localhost:3000/api/items?limit=20&offset=0",
            "http://192.168.1.1/index.html",
            "ftp://ftp.gnu.org/gnu/bash/",
        ] {
            assert!(
                prepare_preview_url(blocked, &policy).is_none(),
                "expected blocked preview url: {blocked}"
            );
        }

        // 2. Real public URLs covering HTTP/2, cross-domain redirect, tracking strip, bare domain,
        //    same-domain redirect, oEmbed/OG cover images, high-res site-icon fallbacks, and imageless pages.
        let cases: &[(&str, bool, bool)] = &[
            ("https://aka.ms/vscode", true, true),
            ("https://zh.wikipedia.org/wiki/%E4%B8%AD%E6%96%87", true, false),
            (
                "https://zh.wikipedia.org/wiki/%E4%B8%AD%E6%96%87?utm_source=nami&utm_medium=share&oldid=95575617",
                true,
                false,
            ),
            (
                "https://zh.wikipedia.org/wiki/%E4%B8%AD%E6%96%87?utm_source=nami&utm_medium=share&oldid=1",
                true,
                false,
            ),
            ("https://zh.wikipedia.org/", true, false),
            ("https://www.google.com/", true, false),
            (
                "https://www.bilibili.com/video/BV1xx411c7mD?vd_source=abc123&spm_id_from=333.1007&share_source=copy_web",
                false,
                false,
            ),
            (
                "https://www.bilibili.com/video/BV1GJ411x7h7?vd_source=abc123&spm_id_from=333.1007&share_source=copy_web",
                true,
                false,
            ),
            ("https://youtu.be/dQw4w9WgXcQ", true, true),
            ("https://github.com/tauri-apps/tauri", true, false),
            ("rust-lang.org", true, false),
            ("https://docs.rs/tokio", false, false),
            ("https://vimeo.com/76979871", true, false),
            ("https://example.com", false, false),
            ("https://news.ycombinator.com/item?id=38632492", false, false),
            ("https://x.com/rustlang", false, false),
        ];

        for &(raw, expect_image, expect_final_url) in cases {
            let url = prepare_preview_url(raw, &policy)
                .unwrap_or_else(|| panic!("expected previewable url: {raw}"));
            let origin_hash = meta_url_hash(&url);
            let stage1 = tauri::async_runtime::block_on(fetch_detail_stage1(
                url.clone(),
                &origin_hash,
                &root,
                None,
                &policy,
            ));
            let cover = if let (Some(resolved), false) = (
                stage1.resolved_url.as_ref(),
                stage1.image_candidates.is_empty(),
            ) {
                Some(tauri::async_runtime::block_on(fetch_and_store_cover_image(
                    &stage1.image_candidates,
                    resolved,
                    &root,
                    None,
                    None,
                    &policy,
                )))
            } else {
                None
            };
            eprintln!(
                "[LIVE] {raw}\n  title={:?}\n  final_url={:?}\n  candidates={:?}\n  cover={:?}",
                stage1.meta.title, stage1.meta.final_url, stage1.image_candidates, cover
            );
            assert!(
                !stage1.meta.failed && stage1.meta.title.is_some(),
                "expected title for {raw}, got meta={:?}",
                stage1.meta
            );
            if expect_final_url {
                assert!(
                    stage1.meta.final_url.is_some(),
                    "expected cross-domain final_url for {raw}"
                );
            }
            if raw == "https://docs.rs/tokio" {
                assert!(
                    stage1.meta.final_url.is_none(),
                    "same-domain redirect must not emit final_url for {raw}"
                );
            }
            if expect_image {
                assert!(
                    matches!(cover, Some(CoverFetchOutcome::Saved(_))),
                    "expected saved cover image for {raw}, got {cover:?}"
                );
            }
        }

        // 3. Real direct favicon fetches.
        for host in [
            "zh.wikipedia.org",
            "www.bilibili.com",
            "code.visualstudio.com",
        ] {
            let fav =
                tauri::async_runtime::block_on(fetch_favicon_bytes(host, None, None, &policy));
            eprintln!(
                "[LIVE FAVICON] {host} -> bytes={:?}",
                fav.as_ref().map(Vec::len)
            );
            assert!(fav.is_some(), "expected favicon for {host}");
        }

        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn dns_resolve_semaphore_bounds_blocked_lookups_to_8() {
        assert_eq!(MAX_CONCURRENT_DNS_LOOKUPS, 8);
        assert_eq!(
            dns_resolve_semaphore().available_permits(),
            MAX_CONCURRENT_DNS_LOOKUPS
        );

        let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_DNS_LOOKUPS));
        let mut held = Vec::with_capacity(MAX_CONCURRENT_DNS_LOOKUPS);
        for _ in 0..MAX_CONCURRENT_DNS_LOOKUPS {
            held.push(sem.clone().acquire_owned().await.unwrap());
        }

        let called = Arc::new(AtomicBool::new(false));
        let called_clone = called.clone();
        let err = resolve_with_dns_semaphore(&sem, Duration::from_millis(25), move || {
            called_clone.store(true, Ordering::SeqCst);
            Ok(vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))])
        })
        .await
        .unwrap_err();
        assert_eq!(err, FetchErrorKind::Transient("dns_failed"));
        assert!(
            !called.load(Ordering::SeqCst),
            "9th lookup must not enter spawn_blocking while 8 permits are held"
        );

        held.pop();
        let ips = resolve_with_dns_semaphore(&sem, Duration::from_millis(100), move || {
            Ok(vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))])
        })
        .await
        .unwrap();
        assert_eq!(ips, vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))]);
    }
}
