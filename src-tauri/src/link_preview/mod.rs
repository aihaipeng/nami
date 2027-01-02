mod cache;
mod html;
mod http;

use crate::{
    media,
    platform::{self, LinkPreviewImageKind},
    AppState,
};
use cache::{
    cache_root as cache_root_in, cover_candidate_hash, favicon_cache_filename, favicon_cache_state,
    favicon_file_exists_async, meta_url_hash, normalize_downloaded_image, now_secs,
    preview_image_file_exists_async, read_cached_meta, read_favicon_bytes_in,
    read_fresh_target_cache, save_cached_meta, spawn_one_time_favicon_cleanup,
    touch_detail_cache_lru, touch_favicon_mtime_in, write_cached_asset, CachedMeta,
    CoverImageCandidate, FaviconCacheState, LINK_PREVIEW_CACHE_DIRTY,
};
use html::{
    extract_social_fallback_oembed, is_bot_interstitial, read_and_parse_html_head,
    ParsedHeadMetadata,
};
use http::{
    cross_domain_final_url, get_following_safe_redirects, http_client, prepare_preview_url,
    read_bounded_bytes, FetchErrorKind, FetchPolicy, RedirectOptions, SafeHttpClient,
};
use nami::net_proxy::SystemProxyConfig;
use reqwest::{header, Url};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{watch, Notify, Semaphore};

pub(crate) use cache::{
    cache_root, favicon_hash, lookup_cached_favicon_memory, prune_caches,
    purge_deleted_link_caches, read_cached_favicon, read_cached_preview_image, take_cache_dirty,
};
#[allow(unused_imports)]
pub(crate) use cache::{detect_raster_mime, prune_caches_in};
pub(crate) use http::{canonical_favicon_host, clear_http_clients, is_valid_hex_hash};
#[allow(unused_imports)]
pub(crate) use http::{is_public_ip, normalize_link_url};

pub(super) const MAX_HTML_BYTES: usize = 512 * 1024;
const MAX_FAVICON_HTML_BYTES: usize = 128 * 1024;
pub(super) const MAX_OEMBED_BYTES: usize = 128 * 1024;
const MAX_FAVICON_DOWNLOAD_BYTES: usize = 512 * 1024;
pub(super) const MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES: usize = 5 * 1024 * 1024;
pub(super) const INITIAL_BODY_CAP: usize = 8 * 1024;
pub(super) const MAX_PREALLOC_BODY_CAP: usize = 256 * 1024;
#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
pub(super) const MAX_PORTABLE_IMAGE_BYTES: usize = 2 * 1024 * 1024;
pub(super) const FAVICON_TARGET_PIXELS: u32 = 44;
const DIRECT_FAVICON_CRISP_MIN_DIM: u32 = 32;
pub(super) const FALLBACK_ICON_COVER_MIN_DIM: u32 = 120;
pub(super) const MAX_PRIMARY_COVER_CANDIDATES: usize = 3;
pub(super) const MAX_FALLBACK_ICON_CANDIDATES: usize = 2;
const PREVIEW_IMAGE_MAX_WIDTH: u32 = 960;
const PREVIEW_IMAGE_MAX_HEIGHT: u32 = 480;
pub(super) const MAX_REDIRECTS: usize = 5;
pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const DNS_CHECK_TIMEOUT: Duration = Duration::from_secs(4);
const FAVICON_TOTAL_TIMEOUT: Duration = Duration::from_secs(6);
const FAVICON_JOB_DEADLINE: Duration = Duration::from_secs(12);
pub(super) const DETAIL_HTML_TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
const DETAIL_JOB_DEADLINE: Duration = Duration::from_secs(11);
const COVER_FRESH_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const DETAIL_IMAGE_TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
const COVER_JOB_DEADLINE: Duration = Duration::from_secs(15);
pub(super) const OEMBED_TOTAL_TIMEOUT: Duration = Duration::from_secs(6);
pub(super) const MAX_PER_LINK_CACHE_PURGE: usize = 64;
pub(super) const IDLE_POOL_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const MAX_IDLE_PER_HOST: usize = 2;
const MAX_CONCURRENT_FAVICONS: usize = 3;
const MAX_CONCURRENT_IMAGE_DECODES: usize = 2;
const MAX_CONCURRENT_BG_REFRESHES: usize = 1;
const MAX_PENDING_BG_REFRESHES: usize = 2;
const MAX_FAVICON_QUEUE: usize = 24;
const MAX_MEMORY_STATUS_ENTRIES: usize = 128;
const MAX_PREFETCH_BATCH_HOSTS: usize = 48;
pub(super) const MAX_TITLE_CHARS: usize = 300;
pub(super) const MAX_CACHED_CLIENTS: usize = 2;
pub(super) const PRUNE_WRITE_INTERVAL: usize = 32;
pub(super) const ORPHAN_IMAGE_MIN_AGE: Duration = Duration::from_secs(60);

pub(super) const META_CACHE_VERSION: u8 = 5;
pub(super) const FAVICON_FRESH_TTL_SECS: u64 = 14 * 24 * 60 * 60;
pub(super) const LINK_PREVIEW_FRESH_TTL_SECS: u64 = 24 * 60 * 60;
const BG_REFRESH_FAILURE_COOLDOWN_SECS: u64 = 60 * 60;
const DETAIL_NETWORK_DWELL: Duration = Duration::from_millis(180);
pub(super) const NEGATIVE_STRUCTURAL_TTL_SECS: u64 = 20 * 60;
pub(super) const NEGATIVE_TRANSIENT_TTL_SECS: u64 = 3 * 60;
const FAVICON_NEGATIVE_TTL_SECS: u64 = 15 * 60;

pub(super) const FAVICON_CACHE_SUFFIX: &str = ".v2.img";
pub(super) const MAX_META_CACHE_FILES: usize = 1024;
pub(super) const MAX_META_CACHE_BYTES: u64 = 8 * 1024 * 1024;
pub(super) const MAX_FAVICON_CACHE_FILES: usize = 600;
pub(super) const MAX_FAVICON_CACHE_BYTES: u64 = 4 * 1024 * 1024;
pub(super) const MAX_IMAGE_CACHE_FILES: usize = 400;
pub(super) const MAX_IMAGE_CACHE_BYTES: u64 = 48 * 1024 * 1024;

pub(super) const SAFARI_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.1 Safari/605.1.15";
pub(super) const SOCIAL_FALLBACK_USER_AGENT: &str =
    "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)";
pub(super) const TWITTER_FALLBACK_USER_AGENT: &str = "Twitterbot/1.0";

pub(super) const HTML_ACCEPT: &str =
    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
pub(super) const IMAGE_ACCEPT: &str =
    "image/png,image/webp,image/jpeg,image/gif,image/x-icon,image/*;q=0.8,*/*;q=0.5";
pub(super) const JSON_ACCEPT: &str = "application/json,text/plain;q=0.5";

pub(super) const INTERSTITIAL_TITLE_MARKERS: &[&str] = &[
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
    pub cache_ttl_secs: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedDetailLinkPreview {
    #[serde(flatten)]
    pub preview: LinkPreviewResult,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_refresh: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FaviconPrefetchResult {
    pub ready: Vec<String>,
    pub missing: Vec<String>,
    pub ttl_secs: HashMap<String, u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FaviconUpdatedEvent {
    host: String,
    ready: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    updated: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkPreviewUpdatedEvent {
    request_id: Option<u64>,
    cache_ttl_secs: u64,
    record_id: String,
    pub origin_url: String,
    title: Option<String>,
    image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    final_url: Option<String>,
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
struct BoundedCooldowns {
    until: HashMap<String, u64>,
    order: VecDeque<String>,
}

impl BoundedCooldowns {
    fn is_active(&self, key: &str, now: u64) -> bool {
        self.until.get(key).is_some_and(|&deadline| now < deadline)
    }

    fn record(&mut self, key: String, deadline: u64) {
        if !self.until.contains_key(&key) {
            self.order.push_back(key.clone());
        }
        self.until.insert(key, deadline);
        while self.until.len() > MAX_MEMORY_STATUS_ENTRIES {
            if let Some(oldest) = self.order.pop_front() {
                self.until.remove(&oldest);
            } else {
                break;
            }
        }
    }

    fn remove(&mut self, key: &str) {
        if self.until.remove(key).is_some() {
            self.order.retain(|item| item != key);
        }
    }

    fn prune_expired(&mut self, now: u64) {
        self.until.retain(|_, &mut deadline| now < deadline);
        let remaining: HashSet<String> = self.until.keys().cloned().collect();
        self.order.retain(|key| remaining.contains(key));
    }

    fn clear(&mut self) {
        self.until.clear();
        self.order.clear();
    }
}

#[derive(Default)]
struct FaviconQueueState {
    pending: VecDeque<String>,
    queued: HashSet<String>,
    stale_refresh_hosts: HashSet<String>,
    in_flight: HashSet<String>,
    status: HashMap<String, FaviconMemoryStatus>,
    status_order: VecDeque<String>,
    stale_refresh_cooldown: BoundedCooldowns,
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

// A cancelled async future may already have handed a write to the blocking pool.
// Serialize the final disk commit with invalidation, never with network work or reads.
#[derive(Debug, Default)]
struct CacheWrites {
    epoch: AtomicU64,
    commit: Mutex<()>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CacheTicket {
    owner: Arc<CacheWrites>,
    epoch: u64,
}

impl CacheWrites {
    fn ticket(self: &Arc<Self>) -> CacheTicket {
        CacheTicket {
            owner: self.clone(),
            epoch: self.epoch.load(Ordering::Acquire),
        }
    }

    fn invalidate(&self) -> std::sync::MutexGuard<'_, ()> {
        let guard = nami::lock_or_recover(&self.commit);
        self.epoch.fetch_add(1, Ordering::AcqRel);
        guard
    }
}

impl CacheTicket {
    pub(crate) fn current(&self) -> bool {
        self.owner.epoch.load(Ordering::Acquire) == self.epoch
    }

    fn commit(&self) -> Option<std::sync::MutexGuard<'_, ()>> {
        let guard = nami::lock_or_recover(&self.owner.commit);
        self.current().then_some(guard)
    }
}

pub(crate) struct DetailRequest {
    generation: u64,
    request_id: Option<u64>,
    cancel: tokio::sync::oneshot::Receiver<()>,
    policy: FetchPolicy,
}

pub(crate) struct LinkPreviewRuntime {
    cache_writes: Arc<CacheWrites>,
    active_request: Mutex<Option<u64>>,
    favicon_state: Arc<Mutex<FaviconQueueState>>,
    favicon_semaphore: Arc<Semaphore>,
    image_decode_semaphore: Arc<Semaphore>,
    bg_refresh_semaphore: Arc<Semaphore>,
    favicon_notify: Arc<Notify>,
    favicon_worker_started: Mutex<bool>,
    detail_generation: AtomicU64,
    detail_stage1_cancel: Mutex<Option<(u64, tokio::sync::oneshot::Sender<()>)>>,
    detail_stage2_cancel: Mutex<Option<(u64, tokio::sync::oneshot::Sender<()>)>>,
    bg_refresh_cancel: watch::Sender<u64>,
    detail_refreshing: Mutex<HashSet<String>>,
    detail_refresh_cooldown: Mutex<BoundedCooldowns>,
}

impl Default for LinkPreviewRuntime {
    fn default() -> Self {
        let (bg_refresh_cancel, _) = watch::channel(0);
        Self {
            active_request: Mutex::new(None),
            cache_writes: Arc::new(CacheWrites::default()),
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
            detail_refresh_cooldown: Mutex::new(BoundedCooldowns::default()),
        }
    }
}

impl LinkPreviewRuntime {
    pub(crate) fn on_clipboard_hidden(&self) {
        self.cancel_detail();
        self.cancel_bg_refreshes();
        let mut state = nami::lock_or_recover(&self.favicon_state);
        state.epoch = state.epoch.wrapping_add(1);
        state.pending.clear();
        state.queued.clear();
        state.stale_refresh_hosts.clear();
        drop(state);
        platform::release_allocator_memory();
    }

    pub(crate) fn on_link_preview_disabled(&self) {
        self.on_clipboard_hidden();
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
            Some(tx) => nami::lock_or_recover(&self.detail_stage1_cancel).replace((generation, tx)),
            None => nami::lock_or_recover(&self.detail_stage1_cancel).take(),
        };
        if let Some((_, cancel)) = prev_s1 {
            let _ = cancel.send(());
        }
        if let Some((_, cancel)) = nami::lock_or_recover(&self.detail_stage2_cancel).take() {
            let _ = cancel.send(());
        }
        generation
    }

    fn register_stage2_cancel(
        &self,
        generation: u64,
        tx: tokio::sync::oneshot::Sender<()>,
    ) -> bool {
        let mut guard = nami::lock_or_recover(&self.detail_stage2_cancel);
        if self.detail_generation.load(Ordering::SeqCst) != generation {
            return false;
        }
        if let Some((_, prev)) = guard.replace((generation, tx)) {
            let _ = prev.send(());
        }
        true
    }

    fn clear_stage1_cancel_if_generation(&self, generation: u64) {
        let mut guard = nami::lock_or_recover(&self.detail_stage1_cancel);
        if guard.as_ref().is_some_and(|(g, _)| *g == generation) {
            guard.take();
        }
    }

    fn clear_stage2_cancel_if_generation(&self, generation: u64) {
        let mut guard = nami::lock_or_recover(&self.detail_stage2_cancel);
        if guard.as_ref().is_some_and(|(g, _)| *g == generation) {
            guard.take();
        }
    }

    pub(crate) fn cache_ticket(&self) -> CacheTicket {
        self.cache_writes.ticket()
    }

    pub(crate) fn begin_request(&self, request_id: Option<u64>) -> DetailRequest {
        let mut active = nami::lock_or_recover(&self.active_request);
        *active = request_id;
        let (tx, cancel) = tokio::sync::oneshot::channel();
        DetailRequest {
            generation: self.begin_detail_generation(Some(tx)),
            request_id,
            cancel,
            policy: FetchPolicy {
                writes: self.cache_writes.ticket(),
                #[cfg(test)]
                allow_loopback: false,
                #[cfg(test)]
                oembed_override: None,
                #[cfg(test)]
                dns_override: None,
            },
        }
    }

    pub(crate) fn cancel_request(&self, request_id: Option<u64>) {
        let mut active = nami::lock_or_recover(&self.active_request);
        if request_id.is_none() || *active == request_id {
            *active = None;
            self.begin_detail_generation(None);
        }
    }

    pub(crate) fn cancel_detail(&self) {
        self.cancel_request(None);
    }

    pub(crate) fn reset_favicon_state(&self) {
        let mut state = nami::lock_or_recover(&self.favicon_state);
        state.epoch = state.epoch.wrapping_add(1);
        state.pending.clear();
        state.queued.clear();
        state.stale_refresh_hosts.clear();
        state.status.clear();
        state.status_order.clear();
        state.stale_refresh_cooldown.clear();
    }

    fn enqueue_favicon_hosts_with_mode(&self, hosts: Vec<String>, is_stale_refresh: bool) {
        if hosts.is_empty() {
            return;
        }
        let mut queue = nami::lock_or_recover(&self.favicon_state);
        for host in hosts {
            if queue.in_flight.contains(&host) {
                continue;
            }
            if is_stale_refresh {
                if !queue.queued.contains(&host) {
                    queue.stale_refresh_hosts.insert(host.clone());
                }
            } else {
                queue.stale_refresh_hosts.remove(&host);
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
                    queue.stale_refresh_hosts.remove(&evicted);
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

    #[cfg(test)]
    fn enqueue_favicon_hosts(&self, hosts: Vec<String>) {
        self.enqueue_favicon_hosts_with_mode(hosts, false);
    }

    pub(crate) fn prune_expired_memory_status(&self) -> usize {
        let now = now_secs();
        let mut removed = 0usize;
        {
            let mut queue = nami::lock_or_recover(&self.favicon_state);
            let before = queue.status.len();
            queue.status.retain(|_, status| match *status {
                FaviconMemoryStatus::Ready => true,
                FaviconMemoryStatus::FailedUntil(until) => now < until,
            });
            removed += before.saturating_sub(queue.status.len());
            let remaining: HashSet<String> = queue.status.keys().cloned().collect();
            queue.status_order.retain(|host| remaining.contains(host));
            queue.stale_refresh_cooldown.prune_expired(now);
        }
        nami::lock_or_recover(&self.detail_refresh_cooldown).prune_expired(now);
        removed + cache::prune_expired_memory_caches()
    }

    #[cfg_attr(
        any(
            not(any(target_os = "macos", target_os = "windows")),
            feature = "portable-ui"
        ),
        allow(dead_code)
    )]
    pub(crate) fn clear_memory_status(&self) {
        let mut queue = nami::lock_or_recover(&self.favicon_state);
        queue.status.clear();
        queue.status_order.clear();
        queue.stale_refresh_cooldown.clear();
        drop(queue);
        cache::clear_memory_caches();
    }

    pub(crate) fn clear_all_caches(&self, root: Option<&Path>) -> u64 {
        self.cancel_detail();
        self.cancel_bg_refreshes();
        self.reset_favicon_state();
        let _guard = self.cache_writes.invalidate();
        nami::lock_or_recover(&self.detail_refreshing).clear();
        nami::lock_or_recover(&self.detail_refresh_cooldown).clear();
        clear_http_clients();
        LINK_PREVIEW_CACHE_DIRTY.store(false, Ordering::Release);
        let mut removed_bytes = 0u64;
        if let Some(root) = root {
            removed_bytes = removed_bytes
                .saturating_add(media::clear_dir_regular_files(&root.join("meta")))
                .saturating_add(media::clear_dir_regular_files(&root.join("images")))
                .saturating_add(media::clear_dir_regular_files(&root.join("favicons")));
            // Evict L2 memory AFTER removing disk files so concurrent readers cannot resurrect them.
            cache::clear_memory_caches_under(root);
        } else {
            cache::clear_memory_caches();
        }
        platform::release_allocator_memory();
        removed_bytes
    }
}

pub(crate) async fn clear_all_caches_async(app: &AppHandle, emit_when_empty: bool) -> u64 {
    let lp_root = cache_root(app);
    let app_for_clear = app.clone();
    let removed = tauri::async_runtime::spawn_blocking(move || {
        app_for_clear
            .state::<AppState>()
            .link_preview
            .clear_all_caches(lp_root.as_deref())
    })
    .await
    .unwrap_or(0);
    if emit_when_empty || removed > 0 {
        emit_cache_cleared(app);
    }
    removed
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

#[derive(Clone, Debug)]
struct Stage1Outcome {
    meta: CachedMeta,
    resolved_url: Option<Url>,
    favicon_candidates: Vec<String>,
    should_persist: bool,
    reused_target_cache: bool,
}

#[cfg(test)]
pub(crate) fn detail_url_hash_for_text(text: &str) -> Option<String> {
    let mut url = normalize_link_url(text)?;
    http::strip_tracking_query_params(&mut url);
    Some(meta_url_hash(&url))
}

fn current_link_proxy() -> SystemProxyConfig {
    nami::net_proxy::current_system_proxy()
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
) -> Result<cache::NormalizedImageBytes, FetchErrorKind> {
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
    #[cfg(any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ))]
    let limit = spec.max_download_bytes.min(MAX_PORTABLE_IMAGE_BYTES);
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    let limit = spec.max_download_bytes;
    let raw = read_bounded_bytes(response, limit).await?;

    let decode_permit = match decode_semaphore {
        Some(sem) => Some(
            sem.clone()
                .acquire_owned()
                .await
                .map_err(|_| FetchErrorKind::Transient("decode_cancelled"))?,
        ),
        None => None,
    };
    let normalized = tauri::async_runtime::spawn_blocking(move || {
        let _permit = decode_permit;
        normalize_downloaded_image(raw, spec.max_w, spec.max_h, spec.kind)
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
    let deadline = tokio::time::Instant::now() + FAVICON_JOB_DEADLINE;
    // 1. Try lightweight `/favicon.ico` first to avoid downloading homepage HTML on most hosts.
    let mut tried_default_ico = None;
    let mut low_res_fallback: Option<Vec<u8>> = None;
    if let Ok(default_ico) = origin.join("/favicon.ico") {
        tried_default_ico = Some(default_ico.as_str().to_string());
        let Ok(attempt) = tokio::time::timeout_at(
            deadline,
            fetch_and_normalize_image(
                client,
                default_ico,
                FAVICON_IMAGE_SPEC,
                None,
                decode_semaphore,
                policy,
            ),
        )
        .await
        else {
            return low_res_fallback;
        };
        if let Ok(img) = attempt {
            if img.source_max_dim >= DIRECT_FAVICON_CRISP_MIN_DIM {
                return Some(img.bytes);
            }
            low_res_fallback = Some(img.bytes);
        }
    }

    if tokio::time::Instant::now() >= deadline {
        return low_res_fallback;
    }

    // 2. Fall back to bounded homepage `<head>` (128 KiB max) to locate crisp PNG / apple-touch-icon.
    let mut candidates = Vec::new();
    let html_opts = RedirectOptions::html(FAVICON_TOTAL_TIMEOUT, SAFARI_USER_AGENT);
    let Ok(html_res) = tokio::time::timeout_at(deadline, async {
        let (resolved_url, response) =
            get_following_safe_redirects(client, origin, &html_opts, policy).await?;
        let parsed =
            read_and_parse_html_head(response, &resolved_url, MAX_FAVICON_HTML_BYTES).await?;
        Ok::<_, FetchErrorKind>((resolved_url, parsed))
    })
    .await
    else {
        return low_res_fallback;
    };
    if let Ok((resolved_url, parsed)) = html_res {
        candidates.extend(parsed.favicon_urls);
        if let Ok(resolved_ico) = resolved_url.join("/favicon.ico") {
            let s: String = resolved_ico.into();
            if tried_default_ico.as_deref() != Some(s.as_str()) && !candidates.contains(&s) {
                candidates.push(s);
            }
        }
    }

    for candidate in candidates.into_iter().take(3) {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        if tried_default_ico.as_deref() == Some(candidate.as_str()) {
            continue;
        }
        let Ok(url) = Url::parse(&candidate) else {
            continue;
        };
        let Ok(attempt) = tokio::time::timeout_at(
            deadline,
            fetch_and_normalize_image(
                client,
                url,
                FAVICON_IMAGE_SPEC,
                None,
                decode_semaphore,
                policy,
            ),
        )
        .await
        else {
            break;
        };
        if let Ok(img) = attempt {
            return Some(img.bytes);
        }
    }

    low_res_fallback
}

async fn fetch_favicon_bytes(
    host: &str,
    proxy: &SystemProxyConfig,
    decode_semaphore: Option<&Arc<Semaphore>>,
    policy: &FetchPolicy,
) -> Option<Vec<u8>> {
    let client = http_client(proxy, policy).ok()?;
    let origin = Url::parse(&format!("https://{host}/")).ok()?;
    fetch_direct_favicon_from_origin(&client, origin, decode_semaphore, policy).await
}

fn emit_favicon_updated(app: &AppHandle, host: String, ready: bool, updated: bool) {
    if let Some(view) = app
        .get_webview("clipboard")
        .or_else(|| app.get_webview("clipboard-detail"))
    {
        let _ = view.emit(
            "clipboard_favicon_updated",
            FaviconUpdatedEvent {
                host,
                ready,
                updated,
            },
        );
    }
}

fn emit_detail_preview_updated(app: &AppHandle, payload: LinkPreviewUpdatedEvent) {
    for label in crate::CLIPBOARD_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("clipboard_link_preview_updated", payload.clone());
        }
    }
}

pub(crate) fn emit_cache_cleared(app: &AppHandle) {
    for label in crate::CLIPBOARD_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("clipboard_cache_cleared", ());
        }
    }
}

fn favicon_write_still_valid(app: &AppHandle, epoch: u64) -> bool {
    let state = app.state::<AppState>();
    let enabled = nami::lock_or_recover(&state.clipboard_options).effective_link_preview_enabled();
    enabled && nami::lock_or_recover(&state.link_preview.favicon_state).epoch == epoch
}

fn detail_stage2_still_valid(app: &AppHandle, generation: u64) -> bool {
    let state = app.state::<AppState>();
    state.link_preview.detail_generation.load(Ordering::SeqCst) == generation
        && nami::lock_or_recover(&state.clipboard_options).effective_link_preview_enabled()
}

fn pop_next_favicon_job(favicon_state: &Mutex<FaviconQueueState>) -> Option<(String, u64, bool)> {
    let mut queue = nami::lock_or_recover(favicon_state);
    let host = queue.pending.pop_back()?;
    queue.queued.remove(&host);
    let is_stale_refresh = queue.stale_refresh_hosts.remove(&host);
    queue.in_flight.insert(host.clone());
    Some((host, queue.epoch, is_stale_refresh))
}

async fn next_favicon_job(
    favicon_state: &Mutex<FaviconQueueState>,
    favicon_notify: &Notify,
) -> (String, u64, bool) {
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
                    let (host, epoch, is_stale_refresh) =
                        next_favicon_job(&favicon_state, &notify).await;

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
                            let mut cancel = inner_app.state::<AppState>().link_preview.bg_refresh_cancel.subscribe();
                            if !favicon_write_still_valid(&inner_app,epoch) {
                                let state = inner_app.state::<AppState>();
                                nami::lock_or_recover(&state.link_preview.favicon_state)
                                    .in_flight
                                    .remove(&inner_host);
                                return;
                            }

                            let writes = inner_app.state::<AppState>().link_preview.cache_writes.ticket();
                            let policy = FetchPolicy::default();
                            let proxy = current_link_proxy();
                            let result = tokio::select! {
                                biased;
                                _ = cancel.changed() => {
                                    nami::lock_or_recover(&inner_app.state::<AppState>().link_preview.favicon_state).in_flight.remove(&inner_host);
                                    return;
                                }
                                bytes = fetch_favicon_bytes(&inner_host, &proxy, Some(&task_decode_sem), &policy) => bytes,
                            };

                            if is_stale_refresh {
                                let mut unchanged_ok = false;
                                let mut updated_ok = false;
                                if favicon_write_still_valid(&inner_app, epoch) {
                                    if let (Some(bytes), Some(root), Some(hash)) = (
                                        result,
                                        cache_root_in(&inner_app),
                                        favicon_hash(&inner_host),
                                    ) {
                                        let root_for_cmp = root.clone();
                                        let host_for_cmp = inner_host.clone();
                                        let bytes_len = bytes.len();
                                        let same_bytes = tauri::async_runtime::spawn_blocking(
                                            move || {
                                                let existing = read_favicon_bytes_in(
                                                    &root_for_cmp,
                                                    &host_for_cmp,
                                                );
                                                if existing.as_ref().is_some_and(|prev| {
                                                    prev.len() == bytes_len
                                                        && prev.as_slice() == bytes.as_slice()
                                                }) {
                                                    touch_favicon_mtime_in(
                                                        &root_for_cmp,
                                                        &host_for_cmp,
                                                    );
                                                    Some(Vec::new())
                                                } else {
                                                    Some(bytes)
                                                }
                                            },
                                        )
                                        .await
                                        .ok()
                                        .flatten();
                                        match same_bytes {
                                            Some(empty) if empty.is_empty() => {
                                                unchanged_ok = true;
                                            }
                                            Some(new_bytes) => {
                                                updated_ok = write_cached_asset(
                                                    &root,
                                                    "favicons",
                                                    favicon_cache_filename(&hash),
                                                    new_bytes,
                                                    &writes,
                                                )
                                                .await;
                                            }
                                            None => {}
                                        }
                                    }
                                }

                                let should_emit = {
                                    let state = inner_app.state::<AppState>();
                                    let mut queue =
                                        nami::lock_or_recover(&state.link_preview.favicon_state);
                                    queue.in_flight.remove(&inner_host);
                                    if queue.epoch == epoch {
                                        queue.record_status(
                                            inner_host.clone(),
                                            FaviconMemoryStatus::Ready,
                                        );
                                        if updated_ok {
                                            queue.stale_refresh_cooldown.remove(&inner_host);
                                            true
                                        } else if unchanged_ok {
                                            queue.stale_refresh_cooldown.remove(&inner_host);
                                            false
                                        } else {
                                            queue.stale_refresh_cooldown.record(
                                                inner_host.clone(),
                                                now_secs()
                                                    .saturating_add(BG_REFRESH_FAILURE_COOLDOWN_SECS),
                                            );
                                            false
                                        }
                                    } else {
                                        false
                                    }
                                };

                                if should_emit {
                                    emit_favicon_updated(&inner_app, inner_host, true, true);
                                }
                                return;
                            }

                            let saved = if favicon_write_still_valid(&inner_app, epoch) {
                                match (
                                    result,
                                    cache_root_in(&inner_app),
                                    favicon_hash(&inner_host),
                                ) {
                                    (Some(bytes), Some(root), Some(hash)) => {
                                        write_cached_asset(
                                            &root,
                                            "favicons",
                                            favicon_cache_filename(&hash),
                                            bytes,
                                            &writes,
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
                                emit_favicon_updated(&inner_app, inner_host, saved, false);
                            }
                        })
                        .await;
                        if let Err(message) = res {
                            eprintln!(
                                "[nami] favicon worker panicked ({message}); clearing in_flight"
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
    proxy: SystemProxyConfig,
) {
    if favicon_urls.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let enabled = nami::lock_or_recover(&state.clipboard_options).effective_link_preview_enabled();
    if !enabled {
        return;
    }
    // Strictly key backfill to the resolved landing host (never overwrite a shortlink host).
    let Some(host) = resolved_url.host_str().and_then(canonical_favicon_host) else {
        return;
    };
    let Some(root) = cache_root_in(app) else {
        return;
    };
    let Ok(permit) = state
        .link_preview
        .favicon_semaphore
        .clone()
        .try_acquire_owned()
    else {
        return;
    };
    let writes = state.link_preview.cache_writes.ticket();
    let epoch = {
        let mut queue = nami::lock_or_recover(&state.link_preview.favicon_state);
        if queue.in_flight.contains(&host)
            || queue.queued.contains(&host)
            || matches!(queue.status.get(&host), Some(FaviconMemoryStatus::Ready))
        {
            return;
        }
        queue.in_flight.insert(host.clone());
        queue.epoch
    };

    let task_app = app.clone();
    let decode_sem = state.link_preview.image_decode_semaphore.clone();
    tauri::async_runtime::spawn(async move {
        let _permit = permit;
        if favicon_file_exists_async(&root, &host).await
            || !favicon_write_still_valid(&task_app, epoch)
        {
            nami::lock_or_recover(&task_app.state::<AppState>().link_preview.favicon_state)
                .in_flight
                .remove(&host);
            return;
        }
        let policy = FetchPolicy::default();
        let mut cancel = task_app
            .state::<AppState>()
            .link_preview
            .bg_refresh_cancel
            .subscribe();
        let mut fetched_bytes = None;
        if let Ok(client) = http_client(&proxy, &policy) {
            for candidate in favicon_urls.into_iter().take(2) {
                let Ok(url) = Url::parse(&candidate) else {
                    continue;
                };
                let result = tokio::select! {
                    biased;
                    _ = cancel.changed() => break,
                    res = fetch_and_normalize_image(&client,url,FAVICON_IMAGE_SPEC,None,Some(&decode_sem),&policy) => res,
                };
                if let Ok(img) = result {
                    fetched_bytes = Some(img.bytes);
                    break;
                }
            }
        }

        let saved = if favicon_write_still_valid(&task_app, epoch) {
            match (fetched_bytes, favicon_hash(&host)) {
                (Some(bytes), Some(hash)) => {
                    write_cached_asset(
                        &root,
                        "favicons",
                        favicon_cache_filename(&hash),
                        bytes,
                        &writes,
                    )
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
            emit_favicon_updated(&task_app, host, true, false);
        }
    });
}

pub(crate) fn prefetch_favicons(app: &AppHandle, raw_hosts: Vec<String>) -> FaviconPrefetchResult {
    let state = app.state::<AppState>();
    let enabled = nami::lock_or_recover(&state.clipboard_options).effective_link_preview_enabled();
    if !enabled {
        return FaviconPrefetchResult::default();
    }

    let root = cache_root_in(app);
    if let Some(root_for_cleanup) = root.as_deref() {
        spawn_one_time_favicon_cleanup(root_for_cleanup);
    }
    let now = now_secs();
    let mut ttl_secs = HashMap::new();
    let mut ready = Vec::new();
    let mut missing = Vec::new();
    let mut to_enqueue_missing = Vec::new();
    let mut to_enqueue_stale = Vec::new();
    let mut seen = HashSet::new();

    for raw in raw_hosts.into_iter().take(MAX_PREFETCH_BATCH_HOSTS) {
        let Some(host) = canonical_favicon_host(&raw) else {
            continue;
        };
        if !seen.insert(host.clone()) {
            continue;
        }
        let disk_state = root
            .as_ref()
            .map(|r| favicon_cache_state(r, &host, FAVICON_FRESH_TTL_SECS))
            .unwrap_or(FaviconCacheState::Missing);
        match disk_state {
            FaviconCacheState::Fresh(_) | FaviconCacheState::Stale => {
                let ttl = match disk_state {
                    FaviconCacheState::Fresh(seconds) => seconds,
                    _ => BG_REFRESH_FAILURE_COOLDOWN_SECS,
                };
                ttl_secs.insert(host.clone(), ttl);
                let is_stale = disk_state == FaviconCacheState::Stale;
                let mut queue = nami::lock_or_recover(&state.link_preview.favicon_state);
                if !matches!(queue.status.get(&host), Some(FaviconMemoryStatus::Ready)) {
                    queue.record_status(host.clone(), FaviconMemoryStatus::Ready);
                }
                if is_stale
                    && !queue.in_flight.contains(&host)
                    && !queue.stale_refresh_cooldown.is_active(&host, now)
                {
                    to_enqueue_stale.push(host.clone());
                }
                drop(queue);
                ready.push(host);
            }
            FaviconCacheState::Missing => {
                let cached_status = nami::lock_or_recover(&state.link_preview.favicon_state)
                    .status
                    .get(&host)
                    .copied();
                if let Some(FaviconMemoryStatus::FailedUntil(until)) = cached_status {
                    if now < until {
                        ttl_secs.insert(host.clone(), until - now);
                        missing.push(host);
                        continue;
                    }
                }
                to_enqueue_missing.push(host);
            }
        }
    }

    if !to_enqueue_stale.is_empty() || !to_enqueue_missing.is_empty() {
        ensure_favicon_worker(app);
        state
            .link_preview
            .enqueue_favicon_hosts_with_mode(to_enqueue_stale, true);
        state
            .link_preview
            .enqueue_favicon_hosts_with_mode(to_enqueue_missing, false);
    }

    FaviconPrefetchResult {
        ready,
        missing,
        ttl_secs,
    }
}

fn build_cover_candidates(parsed: &mut ParsedHeadMetadata) -> Vec<CoverImageCandidate> {
    let mut candidates: Vec<CoverImageCandidate> = parsed
        .image_urls
        .drain(..)
        .take(MAX_PRIMARY_COVER_CANDIDATES)
        .map(CoverImageCandidate::primary)
        .collect();
    for fallback_url in parsed.fallback_icon_urls.drain(..) {
        if !candidates.iter().any(|c| c.url == fallback_url) {
            candidates.push(CoverImageCandidate::fallback(fallback_url));
        }
    }
    candidates
}

impl Stage1Outcome {
    fn failed(err: FetchErrorKind, fetched_at_secs: u64) -> Self {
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
            favicon_candidates: Vec::new(),
            should_persist: neg_ttl.is_some(),
            reused_target_cache: false,
        }
    }
}

async fn fetch_detail_stage1(
    origin_url: Url,
    origin_hash: &str,
    root: &Path,
    proxy: &SystemProxyConfig,
    policy: &FetchPolicy,
) -> Stage1Outcome {
    fetch_detail_with_cache(origin_url, origin_hash, root, proxy, policy, None).await
}

async fn fetch_detail_with_cache(
    origin_url: Url,
    origin_hash: &str,
    root: &Path,
    proxy: &SystemProxyConfig,
    policy: &FetchPolicy,
    existing: Option<&CachedMeta>,
) -> Stage1Outcome {
    tokio::time::timeout(
        DETAIL_JOB_DEADLINE,
        fetch_page_head(origin_url, origin_hash, root, proxy, policy, existing),
    )
    .await
    .unwrap_or_else(|_| Stage1Outcome::failed(FetchErrorKind::Transient("timeout"), now_secs()))
}

async fn fetch_page_head(
    origin_url: Url,
    origin_hash: &str,
    root: &Path,
    proxy: &SystemProxyConfig,
    policy: &FetchPolicy,
    existing: Option<&CachedMeta>,
) -> Stage1Outcome {
    let fetched_at_secs = now_secs();
    let make_failed = |err| Stage1Outcome::failed(err, fetched_at_secs);
    let client = match http_client(proxy, policy) {
        Ok(client) => client,
        Err(err) => return make_failed(err),
    };

    let mut html_opts = RedirectOptions::html(DETAIL_HTML_TOTAL_TIMEOUT, SAFARI_USER_AGENT);
    if let Some(prev) =
        existing.filter(|m| m.validator.is_some() && m.resolved_url.is_none() && !m.failed)
    {
        // An unchanged HTML document does not imply an unchanged image at the same URL.
        if !prev.has_image
            || fresh_cover(root, prev.image_hash.as_deref().unwrap_or(origin_hash)).await
        {
            html_opts.validator = prev.validator.as_ref();
        }
    }
    let mut validator = None;

    let primary =
        get_following_safe_redirects(&client, origin_url.clone(), &html_opts, policy).await;

    let mut resolved_url = origin_url.clone();
    let mut parsed = ParsedHeadMetadata::default();
    let mut primary_err: Option<FetchErrorKind> = None;
    let mut interstitial = false;

    match primary {
        Ok((resolved, response)) => {
            resolved_url = resolved;
            if response.status() == reqwest::StatusCode::NOT_MODIFIED {
                if let Some(previous) = existing {
                    let mut meta = previous.clone();
                    meta.fetched_at_secs = fetched_at_secs;
                    if let Some(next) = http::PageValidator::from_headers(response.headers()) {
                        meta.validator = Some(next);
                    }
                    return Stage1Outcome {
                        meta,
                        resolved_url: None,
                        favicon_candidates: Vec::new(),
                        should_persist: true,
                        reused_target_cache: true,
                    };
                }
            }
            if resolved_url == origin_url {
                validator = http::PageValidator::from_headers(response.headers());
            }

            // Single-direction read-through cache reuse when redirected to another canonical URL:
            // reuse fresh landing-page metadata/image for this shortlink without ever writing
            // back to the landing page's own cache key (prevents cross-URL cache poisoning).
            if resolved_url != origin_url {
                let target_hash_read = meta_url_hash(&resolved_url);
                let root_for_read = root.to_path_buf();
                let reused = tauri::async_runtime::spawn_blocking(move || {
                    read_fresh_target_cache(&root_for_read, &target_hash_read, fetched_at_secs)
                })
                .await
                .ok()
                .flatten();

                if let Some(target_meta) = reused {
                    let has_usable_image = match target_meta.image_hash.as_deref() {
                        Some(h) => preview_image_file_exists_async(root, h).await,
                        None => false,
                    };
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
                            fetched_at_secs: target_meta.fetched_at_secs,
                            ..CachedMeta::default()
                        },
                        resolved_url: Some(resolved_url),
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

    let defer_cover = html::should_defer_social_cover(&resolved_url, &parsed, policy);
    if parsed.title.is_none() {
        validator = None;
        extract_social_fallback_oembed(
            &client,
            &origin_url,
            &mut resolved_url,
            &mut parsed,
            &mut primary_err,
            &mut interstitial,
            policy,
        )
        .await;
    }

    if let Some(err) = primary_err {
        return make_failed(err);
    }

    let final_url = cross_domain_final_url(&origin_url, &resolved_url);
    let image_candidates = build_cover_candidates(&mut parsed);
    if interstitial || (parsed.title.is_none() && image_candidates.is_empty()) {
        let kind = if interstitial {
            FetchErrorKind::Transient("bot_interstitial")
        } else {
            FetchErrorKind::Structural("empty_metadata")
        };
        return make_failed(kind);
    }

    let pending_resolved =
        (defer_cover || !image_candidates.is_empty()).then(|| resolved_url.as_str().to_string());
    Stage1Outcome {
        meta: CachedMeta {
            version: META_CACHE_VERSION,
            title: parsed.title,
            validator,
            defer_cover,
            final_url,
            resolved_url: pending_resolved,
            pending_image_candidates: image_candidates,
            fetched_at_secs,
            ..CachedMeta::default()
        },
        resolved_url: Some(resolved_url),
        favicon_candidates: parsed.favicon_urls,
        should_persist: true,
        reused_target_cache: false,
    }
}

async fn fresh_cover(root: &Path, hash: &str) -> bool {
    let path = root.join("images").join(format!("{hash}.img"));
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::symlink_metadata(path).is_ok_and(|file| {
            file.is_file()
                && file.len() > 0
                && file
                    .modified()
                    .and_then(|t| t.elapsed().map_err(std::io::Error::other))
                    .is_ok_and(|age| age < COVER_FRESH_TTL)
        })
    })
    .await
    .unwrap_or(false)
}

#[cfg(test)]
async fn fetch_and_store_cover_image(
    candidates: &[CoverImageCandidate],
    resolved_url: &Url,
    root: &Path,
    proxy: &SystemProxyConfig,
    decode_semaphore: Option<&Arc<Semaphore>>,
    policy: &FetchPolicy,
) -> CoverFetchOutcome {
    fetch_cover(
        candidates,
        resolved_url,
        root,
        proxy,
        decode_semaphore,
        policy,
        false,
    )
    .await
}

async fn fetch_cover(
    candidates: &[CoverImageCandidate],
    resolved_url: &Url,
    root: &Path,
    proxy: &SystemProxyConfig,
    decode_semaphore: Option<&Arc<Semaphore>>,
    policy: &FetchPolicy,
    defer_cover: bool,
) -> CoverFetchOutcome {
    let deadline = tokio::time::Instant::now() + COVER_JOB_DEADLINE;
    let Ok(client) = http_client(proxy, policy) else {
        return CoverFetchOutcome::TransientFailure;
    };
    let mut supplemental = Vec::new();
    if defer_cover {
        let mut head = ParsedHeadMetadata::default();
        let mut resolved = resolved_url.clone();
        let mut error = None;
        let mut blocked = false;
        if tokio::time::timeout_at(
            deadline,
            extract_social_fallback_oembed(
                &client,
                resolved_url,
                &mut resolved,
                &mut head,
                &mut error,
                &mut blocked,
                policy,
            ),
        )
        .await
        .is_err()
        {
            return CoverFetchOutcome::TransientFailure;
        }
        supplemental = head
            .image_urls
            .into_iter()
            .map(CoverImageCandidate::primary)
            .collect();
    }
    let same_origin_referer = resolved_url
        .host_str()
        .map(|host| format!("{}://{host}/", resolved_url.scheme()));
    let mut saw_primary_transient = false;
    let mut saw_transient = false;

    for candidate in supplemental
        .iter()
        .chain(candidates)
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
        if fresh_cover(root, &img_hash).await {
            return CoverFetchOutcome::Saved(img_hash);
        }
        if tokio::time::Instant::now() >= deadline {
            saw_transient = true;
            break;
        }

        let Ok(first_attempt) = tokio::time::timeout_at(
            deadline,
            fetch_and_normalize_image(
                &client,
                image_url.clone(),
                COVER_IMAGE_SPEC,
                None,
                decode_semaphore,
                policy,
            ),
        )
        .await
        else {
            saw_transient = true;
            break;
        };

        let attempt = match first_attempt {
            Err(FetchErrorKind::Transient("http_status_403")) if same_origin_referer.is_some() => {
                if tokio::time::Instant::now() >= deadline {
                    saw_transient = true;
                    break;
                }
                match tokio::time::timeout_at(
                    deadline,
                    fetch_and_normalize_image(
                        &client,
                        image_url,
                        COVER_IMAGE_SPEC,
                        same_origin_referer.as_deref(),
                        decode_semaphore,
                        policy,
                    ),
                )
                .await
                {
                    Ok(res) => res,
                    Err(_) => {
                        saw_transient = true;
                        break;
                    }
                }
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
        if write_cached_asset(
            root,
            "images",
            format!("{img_hash}.img"),
            img.bytes,
            &policy.writes,
        )
        .await
        {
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
            meta.defer_cover = false;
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
            meta.defer_cover = false;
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

fn pending_stage2_resume(meta: &CachedMeta, now: u64) -> Option<Url> {
    if meta.failed || meta.has_image || now < meta.image_retry_after_secs {
        return None;
    }
    meta.resolved_url
        .as_deref()
        .and_then(|raw| Url::parse(raw).ok())
}

struct BgRefreshJob {
    url: Url,
    origin_hash: String,
    root: PathBuf,
    proxy: SystemProxyConfig,
    decode_semaphore: Option<Arc<Semaphore>>,
    policy: FetchPolicy,
    existing: Option<CachedMeta>,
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
        existing,
    } = job;
    let aborted = |rx: &watch::Receiver<u64>| {
        !policy.writes.current() || !can_commit() || rx.has_changed().unwrap_or(true)
    };
    if aborted(&cancel_rx) {
        return None;
    }
    let mut stage1 = tokio::select! {
        biased;
        _ = cancel_rx.changed() => return None,
        res = fetch_detail_with_cache(url, &origin_hash, &root, &proxy, &policy, existing.as_ref()) => res,
    };
    if !stage1.should_persist || aborted(&cancel_rx) {
        return None;
    }
    if !stage1.reused_target_cache && stage1.meta.resolved_url.is_some() {
        if let Some(ref resolved) = stage1.resolved_url {
            let outcome = tokio::select! {
                biased;
                _ = cancel_rx.changed() => return None,
                res = fetch_cover(
                    &stage1.meta.pending_image_candidates,
                    resolved,
                    &root,
                    &proxy,
                    decode_semaphore.as_ref(),
                    &policy,
                    stage1.meta.defer_cover,
                ) => res,
            };
            if aborted(&cancel_rx) {
                return None;
            }
            let transient_cover_failure = matches!(outcome, CoverFetchOutcome::TransientFailure);
            apply_cover_outcome(&mut stage1.meta, outcome, now_secs());
            if transient_cover_failure {
                if let Some(prev) = existing.as_ref() {
                    let prev_img_hash = prev.image_hash.as_deref().unwrap_or(&origin_hash);
                    if prev.has_image && preview_image_file_exists_async(&root, prev_img_hash).await
                    {
                        stage1.meta.has_image = true;
                        stage1.meta.image_hash = prev.image_hash.clone();
                        stage1.meta.image_retry_after_secs =
                            now_secs().saturating_add(NEGATIVE_TRANSIENT_TTL_SECS);
                        stage1.meta.failed = false;
                        stage1.meta.negative_ttl_secs = 0;
                    }
                    if stage1.meta.title.is_none() && prev.title.is_some() {
                        stage1.meta.title = prev.title.clone();
                    }
                }
            }
        }
    }
    if stage1.meta.title.is_none() && !stage1.meta.has_image {
        if existing
            .as_ref()
            .is_some_and(|prev| prev.title.is_some() || prev.has_image)
        {
            return None;
        }
        stage1.meta.failed = true;
        if stage1.meta.negative_ttl_secs == 0 {
            stage1.meta.negative_ttl_secs = NEGATIVE_TRANSIENT_TTL_SECS;
        }
    }
    if aborted(&cancel_rx) {
        return None;
    }
    save_cached_meta(&root, &origin_hash, &stage1.meta, &policy.writes).await;
    Some(stage1.meta)
}

#[cfg(test)]
async fn refresh_detail_full(
    url: Url,
    origin_hash: String,
    root: PathBuf,
    proxy: SystemProxyConfig,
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
            existing: None,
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

fn remaining_ttl(meta: &CachedMeta, now: u64) -> u64 {
    let lifetime = if meta.failed {
        effective_negative_ttl(meta)
    } else {
        LINK_PREVIEW_FRESH_TTL_SECS
    };
    let Some(age) = now.checked_sub(meta.fetched_at_secs) else {
        return 0;
    };
    let ttl = lifetime.saturating_sub(age);
    if !meta.failed && meta.resolved_url.is_some() {
        ttl.min(meta.image_retry_after_secs.saturating_sub(now))
    } else {
        ttl
    }
}

fn meta_to_result_at(
    meta: &CachedMeta,
    origin_hash: &str,
    image_pending: bool,
    now: u64,
) -> LinkPreviewResult {
    let image_hash = meta.image_hash.as_deref().unwrap_or(origin_hash);
    LinkPreviewResult {
        title: meta.title.clone(),
        image_url: meta.has_image.then(|| {
            media::media_url(&format!(
                "/link-preview/{image_hash}?v={}",
                meta.fetched_at_secs
            ))
        }),
        final_url: meta.final_url.clone(),
        image_pending,
        cache_ttl_secs: remaining_ttl(meta, now),
    }
}

fn meta_to_result(meta: &CachedMeta, origin_hash: &str, image_pending: bool) -> LinkPreviewResult {
    meta_to_result_at(meta, origin_hash, image_pending, now_secs())
}

struct Stage2Job {
    request_id: Option<u64>,
    policy: FetchPolicy,
    record_id: String,
    origin_url: String,
    origin_hash: String,
    meta: CachedMeta,
    resolved_url: Url,
    root: PathBuf,
    proxy: SystemProxyConfig,
    generation: u64,
}

fn is_detail_meta_fresh(fetched_at_secs: u64, now: u64) -> bool {
    now.checked_sub(fetched_at_secs)
        .is_some_and(|age| age < LINK_PREVIEW_FRESH_TTL_SECS)
}

struct DetailRefreshTarget {
    request_id: Option<u64>,
    policy: FetchPolicy,
    record_id: String,
    origin_url: String,
    existing: CachedMeta,
    dwell_generation: u64,
}

fn spawn_background_refresh(
    app: &AppHandle,
    url: Url,
    origin_hash: String,
    root: PathBuf,
    target: DetailRefreshTarget,
) {
    let state = app.state::<AppState>();
    if !nami::lock_or_recover(&state.clipboard_options).effective_link_preview_enabled() {
        return;
    }
    if nami::lock_or_recover(&state.link_preview.detail_refresh_cooldown)
        .is_active(&origin_hash, now_secs())
    {
        return;
    }

    let proxy = current_link_proxy();
    let bg_app = app.clone();
    let check_app = app.clone();
    let emit_app = app.clone();
    let bg_sem = state.link_preview.bg_refresh_semaphore.clone();
    let decode_sem = state.link_preview.image_decode_semaphore.clone();
    let mut cancel_rx = state.link_preview.bg_refresh_cancel.subscribe();
    let cancel_observer = cancel_rx.clone();
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            biased;
            _ = cancel_rx.changed() => return,
            _ = tokio::time::sleep(DETAIL_NETWORK_DWELL) => {}
        }
        let state = bg_app.state::<AppState>();
        if state.link_preview.detail_generation.load(Ordering::SeqCst) != target.dwell_generation
            || !nami::lock_or_recover(&state.clipboard_options).effective_link_preview_enabled()
            || nami::lock_or_recover(&state.link_preview.detail_refresh_cooldown)
                .is_active(&origin_hash, now_secs())
        {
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
        let writes = target.policy.writes.clone();
        let outcome = run_cancellable_bg_refresh(
            BgRefreshJob {
                url,
                origin_hash: origin_hash.clone(),
                root,
                proxy,
                decode_semaphore: Some(decode_sem),
                policy: target.policy,
                existing: Some(target.existing),
            },
            cancel_rx,
            move || {
                nami::lock_or_recover(&check_app.state::<AppState>().clipboard_options)
                    .effective_link_preview_enabled()
            },
        )
        .await;
        let still_enabled = nami::lock_or_recover(&emit_app.state::<AppState>().clipboard_options)
            .effective_link_preview_enabled();
        match outcome {
            Some(new_meta) => {
                nami::lock_or_recover(
                    &emit_app
                        .state::<AppState>()
                        .link_preview
                        .detail_refresh_cooldown,
                )
                .remove(&origin_hash);
                if writes.current()
                    && still_enabled
                    && !cancel_observer.has_changed().unwrap_or(true)
                {
                    let result = meta_to_result(&new_meta, &origin_hash, false);
                    emit_detail_preview_updated(
                        &emit_app,
                        LinkPreviewUpdatedEvent {
                            request_id: target.request_id,
                            cache_ttl_secs: result.cache_ttl_secs,
                            record_id: target.record_id,
                            origin_url: target.origin_url,
                            title: result.title,
                            image_url: result.image_url,
                            final_url: result.final_url,
                        },
                    );
                }
            }
            None => {
                if writes.current()
                    && still_enabled
                    && !cancel_observer.has_changed().unwrap_or(true)
                {
                    nami::lock_or_recover(
                        &emit_app
                            .state::<AppState>()
                            .link_preview
                            .detail_refresh_cooldown,
                    )
                    .record(
                        origin_hash,
                        now_secs().saturating_add(BG_REFRESH_FAILURE_COOLDOWN_SECS),
                    );
                }
            }
        }
    });
}

fn spawn_detail_stage2(app: &AppHandle, job: Stage2Job) -> bool {
    let state = app.state::<AppState>();
    let (s2_tx, s2_rx) = tokio::sync::oneshot::channel::<()>();
    if !state
        .link_preview
        .register_stage2_cancel(job.generation, s2_tx)
    {
        return false;
    }

    let bg_app = app.clone();
    let decode_sem = state.link_preview.image_decode_semaphore.clone();
    tauri::async_runtime::spawn(async move {
        let Stage2Job {
            request_id,
            policy,
            record_id,
            origin_url,
            origin_hash,
            mut meta,
            resolved_url,
            root,
            proxy,
            generation,
        } = job;

        let image_outcome = tokio::select! {
            _ = s2_rx => return,
            res = fetch_cover(
                &meta.pending_image_candidates,
                &resolved_url,
                &root,
                &proxy,
                Some(&decode_sem),
                &policy,
                meta.defer_cover,
            ) => res,
        };

        if !detail_stage2_still_valid(&bg_app, generation) || !policy.writes.current() {
            return;
        }

        apply_cover_outcome(&mut meta, image_outcome, now_secs());

        save_cached_meta(&root, &origin_hash, &meta, &policy.writes).await;

        if !detail_stage2_still_valid(&bg_app, generation) || !policy.writes.current() {
            return;
        }
        bg_app
            .state::<AppState>()
            .link_preview
            .clear_stage2_cancel_if_generation(generation);

        let result = meta_to_result(&meta, &origin_hash, false);
        emit_detail_preview_updated(
            &bg_app,
            LinkPreviewUpdatedEvent {
                request_id,
                cache_ttl_secs: result.cache_ttl_secs,
                record_id,
                origin_url,
                title: result.title,
                image_url: result.image_url,
                final_url: result.final_url,
            },
        );
    });
    true
}

fn read_validated_cached_meta(
    root: &Path,
    origin_hash: &str,
    now: u64,
    touch_stale: bool,
) -> Option<(CachedMeta, bool)> {
    let mut meta = read_cached_meta(root, origin_hash)?;
    if meta.version != META_CACHE_VERSION || meta.fetched_at_secs > now {
        return None;
    }
    let mut missing = false;
    if !meta.failed {
        if meta.has_image {
            let hash = meta.image_hash.as_deref().unwrap_or(origin_hash);
            missing = !is_valid_hex_hash(hash) || !cache::preview_image_file_exists(root, hash);
            if missing {
                meta.has_image = false;
                meta.image_hash = None;
                meta.validator = None;
            }
        }
        if touch_stale && !is_detail_meta_fresh(meta.fetched_at_secs, now) {
            touch_detail_cache_lru(root, origin_hash);
        }
    }
    Some((meta, missing))
}

fn needs_detail_background_refresh(meta: &CachedMeta, missing: bool, now: u64) -> bool {
    missing
        || !is_detail_meta_fresh(meta.fetched_at_secs, now)
        || (meta.has_image
            && meta.image_retry_after_secs != 0
            && now >= meta.image_retry_after_secs)
}

fn lookup_cached_detail_preview_in(
    root: &Path,
    raw_text: &str,
    now: u64,
    policy: &FetchPolicy,
) -> Option<CachedDetailLinkPreview> {
    let url = prepare_preview_url(raw_text, policy)?;
    let origin_hash = meta_url_hash(&url);
    let (meta, missing) = read_validated_cached_meta(root, &origin_hash, now, false)?;
    if meta.failed {
        return should_serve_negative_cache(&meta, now).then(|| CachedDetailLinkPreview {
            preview: LinkPreviewResult {
                cache_ttl_secs: remaining_ttl(&meta, now),
                ..Default::default()
            },
            needs_refresh: false,
        });
    }
    let mut preview = meta_to_result_at(&meta, &origin_hash, false, now);
    let needs_refresh = needs_detail_background_refresh(&meta, missing, now)
        || pending_stage2_resume(&meta, now).is_some();
    if needs_refresh {
        preview.cache_ttl_secs = 0;
    }
    Some(CachedDetailLinkPreview {
        preview,
        needs_refresh,
    })
}

pub(crate) fn lookup_cached_detail_preview(
    root: &Path,
    raw_text: &str,
    ticket: &CacheTicket,
) -> Option<CachedDetailLinkPreview> {
    if !ticket.current() {
        return None;
    }
    let policy = FetchPolicy {
        writes: ticket.clone(),
        #[cfg(test)]
        allow_loopback: false,
        #[cfg(test)]
        oembed_override: None,
        #[cfg(test)]
        dns_override: None,
    };
    let hit = lookup_cached_detail_preview_in(root, raw_text, now_secs(), &policy)?;
    ticket.current().then_some(hit)
}

pub(crate) async fn load_detail_preview(
    app: &AppHandle,
    record_id: String,
    raw_text: String,
    request: DetailRequest,
) -> LinkPreviewResult {
    let state = app.state::<AppState>();
    let runtime = &state.link_preview;
    let DetailRequest {
        generation,
        request_id,
        mut cancel,
        policy,
    } = request;
    let current = || {
        runtime.detail_generation.load(Ordering::SeqCst) == generation && policy.writes.current()
    };
    if !current()
        || !nami::lock_or_recover(&state.clipboard_options).effective_link_preview_enabled()
    {
        return LinkPreviewResult::default();
    }
    let Some(url) = prepare_preview_url(&raw_text, &policy) else {
        return LinkPreviewResult::default();
    };
    let Some(root) = cache_root_in(app) else {
        return LinkPreviewResult::default();
    };
    spawn_one_time_favicon_cleanup(&root);
    let origin_hash = meta_url_hash(&url);
    let now = now_secs();
    let root_for_read = root.clone();
    let hash_for_read = origin_hash.clone();
    // One blocking hop for the entire disk hit, including validation of any shared image.
    let cached = tauri::async_runtime::spawn_blocking(move || {
        read_validated_cached_meta(&root_for_read, &hash_for_read, now, true)
    })
    .await
    .ok()
    .flatten();
    if !current() {
        return LinkPreviewResult::default();
    }
    if let Some((meta, missing)) = cached {
        if should_serve_negative_cache(&meta, now) {
            return LinkPreviewResult {
                cache_ttl_secs: remaining_ttl(&meta, now),
                ..Default::default()
            };
        }
        if !meta.failed {
            let mut result = meta_to_result(&meta, &origin_hash, false);
            if needs_detail_background_refresh(&meta, missing, now) {
                result.cache_ttl_secs = 0;
                spawn_background_refresh(
                    app,
                    url,
                    origin_hash,
                    root,
                    DetailRefreshTarget {
                        record_id,
                        origin_url: raw_text,
                        request_id,
                        policy,
                        existing: meta,
                        dwell_generation: generation,
                    },
                );
            } else if let Some(resolved_url) = pending_stage2_resume(&meta, now) {
                let proxy = current_link_proxy();
                result.image_pending = spawn_detail_stage2(
                    app,
                    Stage2Job {
                        record_id,
                        origin_url: raw_text,
                        request_id,
                        policy,
                        origin_hash,
                        meta,
                        resolved_url,
                        root,
                        proxy,
                        generation,
                    },
                );
                result.cache_ttl_secs = 0;
            }
            return result;
        }
    }
    tokio::select! {
        biased;
        _ = &mut cancel => return LinkPreviewResult::default(),
        _ = tokio::time::sleep(DETAIL_NETWORK_DWELL) => {}
    }
    if !current() {
        return LinkPreviewResult::default();
    }
    let proxy = current_link_proxy();
    let stage1 = tokio::select! {
        biased;
        _ = cancel => return LinkPreviewResult::default(),
        outcome = fetch_detail_stage1(url, &origin_hash, &root, &proxy, &policy) => outcome,
    };
    runtime.clear_stage1_cancel_if_generation(generation);
    if !current() {
        return LinkPreviewResult::default();
    }
    if stage1.should_persist {
        save_cached_meta(&root, &origin_hash, &stage1.meta, &policy.writes).await;
    }
    if !current() || !stage1.should_persist {
        return LinkPreviewResult::default();
    }
    let mut result = meta_to_result(&stage1.meta, &origin_hash, false);
    if let Some(resolved_url) = stage1.resolved_url {
        if !stage1.favicon_candidates.is_empty() {
            spawn_resolved_host_favicon_backfill(
                app,
                &resolved_url,
                stage1.favicon_candidates,
                proxy.clone(),
            );
        }
        if stage1.meta.resolved_url.is_some() {
            result.image_pending = spawn_detail_stage2(
                app,
                Stage2Job {
                    record_id,
                    origin_url: raw_text,
                    request_id,
                    policy,
                    origin_hash,
                    meta: stage1.meta,
                    resolved_url,
                    root,
                    proxy,
                    generation,
                },
            );
            result.cache_ttl_secs = 0;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::cache::*;
    use super::html::*;
    use super::http::*;
    use super::*;
    use reqwest::{dns::Resolve, StatusCode};
    use std::io::{Read, Write};
    use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    #[test]
    #[ignore = "local preview performance matrix"]
    fn bench_title_only_and_dense_head() {
        let root = std::env::temp_dir().join(format!("nami-bench-lp-{}", uuid::Uuid::new_v4()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut requests = 0;
            for conn in listener.incoming() {
                let mut stream = conn.unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                if path == "/end" {
                    break;
                }
                requests += 1;
                if path == "/" {
                    std::thread::sleep(Duration::from_millis(50));
                }
                let body = if path == "/" {
                    "<head></head>"
                } else {
                    "<head><title>Content</title></head>"
                };
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
            }
            requests
        });
        let mut samples = vec![];
        tauri::async_runtime::block_on(async {
            for i in 0..30 {
                let url = Url::parse(&format!("http://{addr}/page{i}")).unwrap();
                let t = std::time::Instant::now();
                let outcome = fetch_detail_stage1(
                    url.clone(),
                    &meta_url_hash(&url),
                    &root,
                    &SystemProxyConfig::default(),
                    &loopback_policy(),
                )
                .await;
                samples.push(t.elapsed().as_micros());
                assert_eq!(outcome.meta.title.as_deref(), Some("Content"));
            }
        });
        TcpStream::connect(addr)
            .unwrap()
            .write_all(b"GET /end HTTP/1.1\r\n\r\n")
            .unwrap();
        samples.sort_unstable();
        let count = server.join().unwrap();
        let url = Url::parse("https://example.org/").unwrap();
        let html = format!(
            "<head><title>{}</title>{}</head>",
            "a ".repeat(110000),
            "<link rel='icon' href='icon.png'>".repeat(8000)
        );
        let mut parse = vec![];
        for _ in 0..30 {
            let start = std::time::Instant::now();
            let head = parse_html_head(std::hint::black_box(&html), &url);
            parse.push(start.elapsed().as_micros());
            assert_eq!(head.title.unwrap().len(), MAX_TITLE_CHARS);
        }
        parse.sort_unstable();
        eprintln!(
            "requests={count} title_us_p50={} title_us_p95={} dense_us_p50={} dense_us_p95={}",
            samples[14], samples[28], parse[14], parse[28]
        );
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(count, 30);
    }

    #[test]
    fn revalidate_direct_page_without_redownloading_unchanged_html() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            let (_, headers) = read_mock_http_request(&mut first);
            assert!(!headers.to_ascii_lowercase().contains("if-none-match:"));
            let body = "<head><title>Known</title></head>";
            write!(first,"HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            let (mut next, _) = listener.accept().unwrap();
            let (_, headers) = read_mock_http_request(&mut next);
            write!(
                next,
                "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            headers
        });
        let root = std::env::temp_dir().join(format!("nami-conditional-{}", uuid::Uuid::new_v4()));
        let url = Url::parse(&format!("http://{addr}/post")).unwrap();
        let origin_hash = meta_url_hash(&url);
        let mut cached = tauri::async_runtime::block_on(refresh_detail_full(
            url.clone(),
            origin_hash.clone(),
            root.clone(),
            SystemProxyConfig::default(),
            None,
            loopback_policy(),
        ));
        assert_eq!(cached.title.as_deref(), Some("Known"));
        cached.fetched_at_secs = 1;
        let (_tx, rx) = watch::channel(0);
        let outcome = tauri::async_runtime::block_on(run_cancellable_bg_refresh(
            BgRefreshJob {
                url,
                origin_hash,
                root: root.clone(),
                proxy: SystemProxyConfig::default(),
                decode_semaphore: None,
                policy: loopback_policy(),
                existing: Some(cached),
            },
            rx,
            || true,
        ));
        let request = server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
        assert!(request
            .to_ascii_lowercase()
            .contains("if-none-match: \"v1\""));
        let revalidated = outcome.unwrap();
        assert_eq!(revalidated.title.as_deref(), Some("Known"));
        assert!(revalidated.fetched_at_secs > 1);
    }

    #[test]
    fn dropped_request_does_not_cancel_successor_or_republish_after_clear() {
        let runtime = LinkPreviewRuntime::default();
        let mut old = runtime.begin_request(Some(12));
        let mut active = runtime.begin_request(Some(13));
        assert!(old.cancel.try_recv().is_ok());
        runtime.cancel_request(Some(12));
        assert!(active.cancel.try_recv().is_err());
        assert_eq!(
            active.generation,
            runtime.detail_generation.load(Ordering::SeqCst)
        );
        let root = std::env::temp_dir().join(format!("nami-epoch-{}", uuid::Uuid::new_v4()));
        runtime.clear_all_caches(Some(&root));
        assert!(active.cancel.try_recv().is_ok());
        tauri::async_runtime::block_on(async {
            save_cached_meta(&root, "late", &CachedMeta::default(), &active.policy.writes).await;
            assert!(
                !write_cached_asset(
                    &root,
                    "images",
                    "late.img".into(),
                    vec![1],
                    &active.policy.writes
                )
                .await
            );
        });
        assert!(!root.exists());
    }

    #[test]
    fn frontend_cache_never_extends_backend_retry_or_expiry() {
        let mut meta = CachedMeta {
            fetched_at_secs: 100,
            ..CachedMeta::default()
        };
        assert_eq!(
            remaining_ttl(&meta, 100 + LINK_PREVIEW_FRESH_TTL_SECS - 2),
            2
        );
        assert_eq!(remaining_ttl(&meta, 100 + LINK_PREVIEW_FRESH_TTL_SECS), 0);
        meta.failed = true;
        meta.negative_ttl_secs = 30;
        assert_eq!(remaining_ttl(&meta, 129), 1);
        meta.failed = false;
        meta.resolved_url = Some("https://example.org/".into());
        meta.image_retry_after_secs = 140;
        assert_eq!(remaining_ttl(&meta, 129), 11);
        assert_eq!(remaining_ttl(&meta, 140), 0);
    }

    #[test]
    fn signed_candidate_stays_in_memory_until_the_cover_is_ready() {
        let root = std::env::temp_dir().join(format!("nami-signed-{}", uuid::Uuid::new_v4()));
        let policy = FetchPolicy::default();
        let mut meta = CachedMeta {
            title: Some("Page".into()),
            pending_image_candidates: vec![CoverImageCandidate::primary(
                "https://cdn.example.org/cover?signature=private".into(),
            )],
            resolved_url: Some("https://example.org/".into()),
            ..Default::default()
        };
        tauri::async_runtime::block_on(async {
            save_cached_meta(&root, "item", &meta, &policy.writes).await;
            assert!(read_cached_meta(&root, "item").is_none());
            assert_eq!(meta.pending_image_candidates.len(), 1);
            apply_cover_outcome(
                &mut meta,
                CoverFetchOutcome::Saved("a".repeat(64)),
                now_secs(),
            );
            save_cached_meta(&root, "item", &meta, &policy.writes).await;
            let stored = read_cached_meta(&root, "item").unwrap();
            assert!(stored.pending_image_candidates.is_empty());
            assert_eq!(stored.title.as_deref(), Some("Page"));
        });
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn titled_social_page_defers_oembed_to_cover_stage() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let root = std::env::temp_dir().join(format!("nami-social-{}", uuid::Uuid::new_v4()));
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = hits.clone();
        let server = std::thread::spawn(move || {
            for conn in listener.incoming() {
                let mut stream = conn.unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                if path == "/end" {
                    break;
                }
                seen.fetch_add(1, Ordering::SeqCst);
                let (ct, body) = match path.as_str() {
                    "/video" => (
                        "text/html",
                        b"<head><title>Immediate</title></head>".to_vec(),
                    ),
                    "/oembed" => (
                        "application/json",
                        br#"{"thumbnail_url":"/cover.png"}"#.to_vec(),
                    ),
                    "/cover.png" => ("image/png", make_rgba_png(200, 120, 255)),
                    _ => panic!("unexpected request"),
                };
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        let policy = FetchPolicy {
            oembed_override: Some(format!("http://{addr}/oembed")),
            ..loopback_policy()
        };
        let url = Url::parse(&format!("http://{addr}/video")).unwrap();
        let stage = tauri::async_runtime::block_on(fetch_detail_stage1(
            url.clone(),
            &meta_url_hash(&url),
            &root,
            &SystemProxyConfig::default(),
            &policy,
        ));
        let first = hits.load(Ordering::SeqCst);
        let result = tauri::async_runtime::block_on(fetch_cover(
            &stage.meta.pending_image_candidates,
            &url,
            &root,
            &SystemProxyConfig::default(),
            None,
            &policy,
            stage.meta.defer_cover,
        ));
        TcpStream::connect(addr)
            .unwrap()
            .write_all(b"GET /end HTTP/1.1\r\n\r\n")
            .unwrap();
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(stage.meta.title.as_deref(), Some("Immediate"));
        assert_eq!(first, 1);
        assert_eq!(hits.load(Ordering::SeqCst), 3);
        assert!(matches!(result, CoverFetchOutcome::Saved(_)));
    }

    #[cfg(any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ))]
    #[test]
    fn portable_rejects_pixel_bombs_before_webview_decode() {
        let mut image = make_rgba_png(128, 128, 255);
        image[16..20].copy_from_slice(&20000u32.to_be_bytes());
        image[20..24].copy_from_slice(&20000u32.to_be_bytes());
        assert!(
            normalize_downloaded_image(image, 960, Some(480), LinkPreviewImageKind::Cover)
                .is_none()
        );
    }

    fn tiny_png() -> &'static [u8] {
        include_bytes!("../../icons/icon.png")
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
        assert!(normalize_link_url("github.com/atheboron/nami#readme").is_none());
        assert_eq!(
            normalize_link_url("https://github.com/atheboron/nami#readme")
                .as_ref()
                .map(Url::as_str),
            Some("https://github.com/atheboron/nami")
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
                SystemProxyConfig::default(),
                None,
                loopback_policy(),
            )
            .await;
            let non_html = refresh_detail_full(
                direct_img,
                direct_hash.clone(),
                root.clone(),
                SystemProxyConfig::default(),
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
        let client = http_client(&SystemProxyConfig::default(), &policy).unwrap();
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

        let stop = Arc::new(AtomicBool::new(false));
        let stop_server = stop.clone();

        let server = std::thread::spawn(move || {
            while let Ok((mut stream, _)) = listener.accept() {
                if stop_server.load(Ordering::SeqCst) {
                    break;
                }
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
                        std::thread::sleep(Duration::from_millis(100));
                        "HTTP/1.1 302 Found\r\nLocation: /slow-2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    }
                    "/slow-2" => {
                        std::thread::sleep(Duration::from_millis(300));
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
                    }
                    _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string(),
                };
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let policy = loopback_policy();
        let client = http_client(&SystemProxyConfig::default(), &policy).unwrap();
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
                total_timeout: Duration::from_millis(260),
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

        stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(addr);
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

        let stop = Arc::new(AtomicBool::new(false));
        let stop_server = stop.clone();

        let server = std::thread::spawn(move || {
            while let Ok((mut stream, _)) = listener.accept() {
                if stop_server.load(Ordering::SeqCst) {
                    break;
                }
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
        let client = http_client(&SystemProxyConfig::default(), &policy).unwrap();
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

        stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(addr);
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
                &SystemProxyConfig::default(),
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
                &SystemProxyConfig::default(),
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
                &SystemProxyConfig::default(),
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
                &SystemProxyConfig::default(),
                &oembed_policy,
            )
            .await;
            assert!(!s4.meta.failed);
            assert_eq!(s4.meta.title.as_deref(), Some("Demo OEmbed Video"));
            assert_eq!(
                s4.meta.pending_image_candidates,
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
            &SystemProxyConfig::default(),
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
            &SystemProxyConfig::default(),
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
        let client = http_client(&SystemProxyConfig::default(), &policy).unwrap();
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
            let stage1 = fetch_detail_stage1(
                post.clone(),
                &meta_url_hash(&post),
                &root,
                &SystemProxyConfig::default(),
                &policy,
            )
            .await;
            assert_eq!(stage1.meta.title.as_deref(), Some("Fast Title"));
            assert_eq!(
                stage1.meta.pending_image_candidates,
                vec![CoverImageCandidate::primary(format!(
                    "{base}/never-waited-in-stage1.png"
                ))]
            );
            assert!(!stage1.meta.has_image);
        });

        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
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
            &SystemProxyConfig::default(),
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
        let resume_url = pending_stage2_resume(&persisted, now).unwrap();
        let resume_candidates = &persisted.pending_image_candidates;
        assert_eq!(resume_url, page_url);

        // 2. First Stage 2 attempt hits transient 503 -> keeps candidates with 3-min cooldown.
        let transient_outcome = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            resume_candidates,
            &resume_url,
            &root,
            &SystemProxyConfig::default(),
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
        let retry_url =
            pending_stage2_resume(&persisted, now + NEGATIVE_TRANSIENT_TTL_SECS).unwrap();
        let saved_outcome = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &persisted.pending_image_candidates,
            &retry_url,
            &root,
            &SystemProxyConfig::default(),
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
            &SystemProxyConfig::default(),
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
            &SystemProxyConfig::default(),
            &policy,
        ));
        assert_eq!(wiki_stage1.meta.title.as_deref(), Some("Wikipedia Page"));
        assert_eq!(
            wiki_stage1.meta.pending_image_candidates,
            vec![CoverImageCandidate::fallback(format!(
                "{base}/touch-160.png"
            ))]
        );
        let wiki_cover = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &wiki_stage1.meta.pending_image_candidates,
            &wiki_url,
            &root,
            &SystemProxyConfig::default(),
            None,
            &policy,
        ));
        let expected_fallback_hash =
            cover_candidate_hash(&wiki_stage1.meta.pending_image_candidates[0]);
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
            &SystemProxyConfig::default(),
            &policy,
        ));
        let small_cover = tauri::async_runtime::block_on(fetch_and_store_cover_image(
            &small_stage1.meta.pending_image_candidates,
            &small_url,
            &root,
            &SystemProxyConfig::default(),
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
            &SystemProxyConfig::default(),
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
            &SystemProxyConfig::default(),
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
                url,
                origin_hash: origin_hash.clone(),
                root: root.clone(),
                proxy: SystemProxyConfig::default(),
                decode_semaphore: None,
                policy: policy.clone(),
                existing: None,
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
                    proxy: SystemProxyConfig::default(),
                    decode_semaphore: None,
                    policy: policy_for_task,
                    existing: None,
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
        // Serialize process-global dirty flag & HTTP client pool checks against parallel link_preview tests.
        let _global_state_guard = super::cache::lock_global_cache_state_exclusive();
        let _ = take_cache_dirty();
        let _ = http_client(&SystemProxyConfig::default(), &policy).unwrap();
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
        assert!(http_client(&SystemProxyConfig::default(), &policy).is_ok());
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
        let github_name = favicon_cache_filename(&favicon_hash("github.com").unwrap());
        write_atomic_file(&fav_dir, &github_name, b"github-v2-bytes").unwrap();

        let (removed, reclaimed) = prune_caches_in(&root);
        assert_eq!(removed, 1);
        assert_eq!(reclaimed, b"old-png-bytes".len() as u64);
        assert!(!fav_dir.join("legacy.png").exists());
        assert!(fav_dir.join(&current_name).exists());
        assert!(fav_dir.join(&github_name).exists());

        let _ = std::fs::remove_dir_all(root);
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
            assert_eq!(job, ("before-poll.example.com".to_string(), 0, false));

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
            assert_eq!(
                raced,
                Some(("race-window.example.com".to_string(), 0, false))
            );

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
            assert_eq!(
                spawned_job,
                ("spawned-worker.example.com".to_string(), 0, false)
            );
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
    fn direct_client_keeps_pinned_safe_resolver_and_blocks_private_dns_targets() {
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

        let direct_policy = FetchPolicy {
            dns_override: Some(rebind_to_private),
            ..FetchPolicy::default()
        };

        // Direct clients always pin SafePublicResolver.
        let key = build_client_cache_key(&SystemProxyConfig::default(), &direct_policy);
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

            // Direct requests reject private DNS targets via the pinned SafePublicResolver.
            let client = http_client(&SystemProxyConfig::default(), &direct_policy).unwrap();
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
                    &direct_policy,
                )
                .await
                .unwrap_err();
                assert_eq!(err, FetchErrorKind::Blocked("private_dns_target"));
            }
        });
    }

    #[test]
    fn system_proxy_blocks_private_ips_dns_rebind_and_private_redirects() {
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
        let proxy_cfg = SystemProxyConfig {
            http_proxy: Some(proxy_url.clone()),
            https_proxy: Some(proxy_url),
            ..Default::default()
        };
        let client = http_client(&proxy_cfg, &policy).unwrap();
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

        // 2. Real public URLs covering HTTP/2, cross-domain redirect, tracking strip,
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
            ("https://rust-lang.org", true, false),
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
                url,
                &origin_hash,
                &root,
                &SystemProxyConfig::default(),
                &policy,
            ));
            let cover = if let (Some(resolved), false) = (
                stage1.resolved_url.as_ref(),
                stage1.meta.pending_image_candidates.is_empty(),
            ) {
                Some(tauri::async_runtime::block_on(fetch_and_store_cover_image(
                    &stage1.meta.pending_image_candidates,
                    resolved,
                    &root,
                    &SystemProxyConfig::default(),
                    None,
                    &policy,
                )))
            } else {
                None
            };
            eprintln!(
                "[LIVE] {raw}\n  title={:?}\n  final_url={:?}\n  candidates={:?}\n  cover={:?}",
                stage1.meta.title,
                stage1.meta.final_url,
                stage1.meta.pending_image_candidates,
                cover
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
            let fav = tauri::async_runtime::block_on(fetch_favicon_bytes(
                host,
                &SystemProxyConfig::default(),
                None,
                &policy,
            ));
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

    #[test]
    fn on_link_preview_disabled_bumps_epoch_and_clears_pending_queues() {
        let runtime = LinkPreviewRuntime::default();
        let initial_epoch = {
            let mut state = nami::lock_or_recover(&runtime.favicon_state);
            state.pending.push_back("example.com".into());
            state.queued.insert("example.com".into());
            state.epoch
        };

        runtime.on_link_preview_disabled();

        let state = nami::lock_or_recover(&runtime.favicon_state);
        assert_eq!(state.epoch, initial_epoch.wrapping_add(1));
        assert!(state.pending.is_empty());
        assert!(state.queued.is_empty());
    }

    #[test]
    fn detail_generation_cancel_slots_do_not_steal_newer_generation() {
        let runtime = LinkPreviewRuntime::default();
        let (s1_tx1, mut s1_rx1) = tokio::sync::oneshot::channel::<()>();
        let gen1 = runtime.begin_detail_generation(Some(s1_tx1));
        let (s2_tx1, mut s2_rx1) = tokio::sync::oneshot::channel::<()>();
        assert!(runtime.register_stage2_cancel(gen1, s2_tx1));

        // Newer generation replaces & cancels gen1's Stage 1 and Stage 2 senders.
        let (s1_tx2, mut s1_rx2) = tokio::sync::oneshot::channel::<()>();
        let gen2 = runtime.begin_detail_generation(Some(s1_tx2));
        assert!(gen2 > gen1);
        assert!(s1_rx1.try_recv().is_ok());
        assert!(s2_rx1.try_recv().is_ok());

        // Stale gen1 completion must NOT clear gen2's Stage 1 sender or register a Stage 2 sender.
        runtime.clear_stage1_cancel_if_generation(gen1);
        assert!(s1_rx2.try_recv().is_err());
        assert_eq!(
            nami::lock_or_recover(&runtime.detail_stage1_cancel)
                .as_ref()
                .map(|(g, _)| *g),
            Some(gen2)
        );
        let (stale_tx, _stale_rx) = tokio::sync::oneshot::channel::<()>();
        assert!(!runtime.register_stage2_cancel(gen1, stale_tx));

        // Registering and clearing Stage 2 for gen2 only clears gen2, never gen3.
        let (s2_tx2, mut s2_rx2) = tokio::sync::oneshot::channel::<()>();
        assert!(runtime.register_stage2_cancel(gen2, s2_tx2));
        runtime.clear_stage2_cancel_if_generation(gen1);
        assert!(s2_rx2.try_recv().is_err());
        assert_eq!(
            nami::lock_or_recover(&runtime.detail_stage2_cancel)
                .as_ref()
                .map(|(g, _)| *g),
            Some(gen2)
        );
        runtime.clear_stage2_cancel_if_generation(gen2);
        assert!(nami::lock_or_recover(&runtime.detail_stage2_cancel).is_none());
    }

    #[test]
    fn link_preview_updated_event_serializes_origin_url() {
        let payload = LinkPreviewUpdatedEvent {
            request_id: Some(42),
            cache_ttl_secs: 30,
            record_id: "rec-1".into(),
            origin_url: "https://example.com/post".into(),
            title: Some("Example".into()),
            image_url: Some("nami-media://localhost/link-preview/abc".into()),
            final_url: Some("https://example.org/final".into()),
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["requestId"], 42);
        assert_eq!(json["cacheTtlSecs"], 30);
        assert_eq!(json["recordId"], "rec-1");
        assert_eq!(json["originUrl"], "https://example.com/post");
        assert_eq!(json["title"], "Example");
        assert_eq!(json["imageUrl"], "nami-media://localhost/link-preview/abc");
        assert_eq!(json["finalUrl"], "https://example.org/final");
    }

    #[test]
    fn purge_deleted_link_caches_removes_targeted_or_clears_meta_on_overflow() {
        let root = std::env::temp_dir().join(format!("nami_lp_purge_{}", uuid::Uuid::new_v4()));
        let meta_dir = root.join("meta");
        std::fs::create_dir_all(&meta_dir).unwrap();

        let url1 = Url::parse("https://example.com/one").unwrap();
        let url2 = Url::parse("https://example.com/two").unwrap();
        let hash1 = meta_url_hash(&url1);
        let hash2 = meta_url_hash(&url2);
        write_cached_meta(&root, &hash1, &CachedMeta::default());
        write_cached_meta(&root, &hash2, &CachedMeta::default());

        purge_deleted_link_caches_in(&root, &[url1.to_string()], false);
        assert!(!meta_dir.join(format!("{hash1}.json")).exists());
        assert!(meta_dir.join(format!("{hash2}.json")).exists());

        purge_deleted_link_caches_in(&root, &[], true);
        assert!(!meta_dir.join(format!("{hash2}.json")).exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detect_raster_mime_delegates_web_formats_and_supports_ico_headers() {
        assert_eq!(detect_raster_mime(b"\x89PNG\r\n\x1a\n"), Some("image/png"));
        assert_eq!(detect_raster_mime(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        assert_eq!(detect_raster_mime(b"GIF87a"), Some("image/gif"));
        assert_eq!(detect_raster_mime(b"GIF89a"), Some("image/gif"));
        assert_eq!(
            detect_raster_mime(b"RIFF\x00\x00\x00\x00WEBP"),
            Some("image/webp")
        );
        assert_eq!(
            detect_raster_mime(&[0x00, 0x00, 0x01, 0x00, 0x01, 0x00]),
            Some("image/x-icon")
        );
        assert_eq!(
            detect_raster_mime(&[0x00, 0x00, 0x02, 0x00, 0x01, 0x00]),
            Some("image/x-icon")
        );
        assert_eq!(detect_raster_mime(b"BM\x00\x00"), None);
        assert_eq!(detect_raster_mime(b"\x00\x00\x00\x1cftypavif"), None);
        assert_eq!(detect_raster_mime(b"<svg></svg>"), None);
    }

    #[test]
    fn preview_host_accepts_public_links_and_skips_sensitive_private_or_non_links() {
        let host = |raw: &str| {
            prepare_preview_url(raw, &FetchPolicy::default())?
                .host_str()
                .and_then(canonical_favicon_host)
        };
        assert_eq!(host("https://example.com/post?token=private"), None);
        assert_eq!(
            host("https://GitHub.COM/atheboron/nami?tab=readme"),
            Some("github.com".into())
        );
        assert_eq!(
            host("https://youtu.be/dQw4w9WgXcQ"),
            Some("youtube.com".into())
        );
        assert_eq!(host("plain text"), None);
        assert_eq!(host("ftp://ftp.example.com/a"), None);
        assert_eq!(host("mailto:team@example.com"), None);
        assert_eq!(host("http://localhost:3000/app"), None);
        assert_eq!(host("http://192.168.1.1/login"), None);
    }

    #[test]
    fn favicon_cache_state_and_detail_lru_touch_handle_fresh_and_stale_files() {
        let root =
            std::env::temp_dir().join(format!("nami-lp-lru-freshness-{}", uuid::Uuid::new_v4()));
        let host = "example.org";
        assert_eq!(
            favicon_cache_state(&root, host, FAVICON_FRESH_TTL_SECS),
            FaviconCacheState::Missing
        );

        let fav_name = favicon_cache_filename(&favicon_hash(host).unwrap());
        let fav_path = root.join("favicons").join(&fav_name);
        write_atomic_file(&root.join("favicons"), &fav_name, tiny_png()).unwrap();
        assert_eq!(
            favicon_cache_state(&root, host, FAVICON_FRESH_TTL_SECS),
            FaviconCacheState::Fresh(FAVICON_FRESH_TTL_SECS)
        );

        let two_days_ago = std::time::SystemTime::now() - Duration::from_secs(48 * 60 * 60);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&fav_path)
            .unwrap()
            .set_modified(two_days_ago)
            .unwrap();
        let expected = FAVICON_FRESH_TTL_SECS - 48 * 60 * 60;
        assert!(matches!(
            favicon_cache_state(&root, host, FAVICON_FRESH_TTL_SECS),
            FaviconCacheState::Fresh(remaining) if remaining.abs_diff(expected) <= 1
        ));

        let fourteen_days_ago =
            std::time::SystemTime::now() - Duration::from_secs(FAVICON_FRESH_TTL_SECS);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&fav_path)
            .unwrap()
            .set_modified(fourteen_days_ago)
            .unwrap();
        assert_eq!(
            favicon_cache_state(&root, host, FAVICON_FRESH_TTL_SECS),
            FaviconCacheState::Stale
        );

        touch_favicon_mtime_in(&root, host);
        assert_eq!(
            favicon_cache_state(&root, host, FAVICON_FRESH_TTL_SECS),
            FaviconCacheState::Fresh(FAVICON_FRESH_TTL_SECS)
        );

        let origin_hash = "b".repeat(64);
        let img_hash = "c".repeat(64);
        let meta_path = root.join("meta").join(format!("{origin_hash}.json"));
        let img_path = root.join("images").join(format!("{img_hash}.img"));
        write_atomic_file(&root.join("meta"), &format!("{origin_hash}.json"), b"{}").unwrap();
        write_atomic_file(&root.join("images"), &format!("{img_hash}.img"), b"img").unwrap();
        for p in [&meta_path, &img_path] {
            std::fs::OpenOptions::new()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(two_days_ago)
                .unwrap();
        }
        let modified = |path: &Path| std::fs::metadata(path).unwrap().modified().unwrap();
        let image_time = modified(&img_path);
        touch_detail_cache_lru(&root, &origin_hash);
        assert_eq!(modified(&img_path), image_time);
        assert!(modified(&meta_path).elapsed().unwrap() < Duration::from_secs(60));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn stale_bg_refresh_never_overwrites_valid_cached_meta_or_cover_on_failure() {
        let root =
            std::env::temp_dir().join(format!("nami-lp-stale-preserve-{}", uuid::Uuid::new_v4()));
        let policy = loopback_policy();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            // Request 1: 503 failure -> Stage 1 fails.
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = read_mock_http_request(&mut stream);
                let _ = stream.write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
            // Request 2: empty HTML with no title and a 503 cover image.
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = read_mock_http_request(&mut stream);
                let body = "<html><head><meta property=\"og:image\" content=\"/cover-503.png\"></head></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = read_mock_http_request(&mut stream);
                let _ = stream.write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });

        let url1 = Url::parse(&format!("http://{addr}/page1")).unwrap();
        let hash1 = meta_url_hash(&url1);
        let img_hash = "d".repeat(64);
        write_atomic_file(&root.join("images"), &format!("{img_hash}.img"), tiny_png()).unwrap();
        let existing1 = CachedMeta {
            version: META_CACHE_VERSION,
            title: Some("Saved Title".into()),
            image_hash: Some(img_hash.clone()),
            has_image: true,
            fetched_at_secs: 100,
            ..CachedMeta::default()
        };
        write_cached_meta(&root, &hash1, &existing1);

        let (_tx1, rx1) = watch::channel(0);
        let outcome1 = tauri::async_runtime::block_on(run_cancellable_bg_refresh(
            BgRefreshJob {
                url: url1,
                origin_hash: hash1.clone(),
                root: root.clone(),
                proxy: SystemProxyConfig::default(),
                decode_semaphore: None,
                policy: policy.clone(),
                existing: Some(existing1),
            },
            rx1,
            || true,
        ));
        assert!(outcome1.is_none());
        let persisted1 = read_cached_meta(&root, &hash1).unwrap();
        assert_eq!(persisted1.title.as_deref(), Some("Saved Title"));
        assert!(persisted1.has_image);

        let url2 = Url::parse(&format!("http://{addr}/page2")).unwrap();
        let hash2 = meta_url_hash(&url2);
        let existing2 = CachedMeta {
            version: META_CACHE_VERSION,
            title: Some("Original Title".into()),
            image_hash: Some(img_hash),
            has_image: true,
            fetched_at_secs: 100,
            ..CachedMeta::default()
        };
        write_cached_meta(&root, &hash2, &existing2);
        let (_tx2, rx2) = watch::channel(0);
        let outcome2 = tauri::async_runtime::block_on(run_cancellable_bg_refresh(
            BgRefreshJob {
                url: url2,
                origin_hash: hash2,
                root: root.clone(),
                proxy: SystemProxyConfig::default(),
                decode_semaphore: None,
                policy,
                existing: Some(existing2),
            },
            rx2,
            || true,
        ));
        let restored = outcome2.expect("transient cover failure should preserve existing snapshot");
        assert_eq!(restored.title.as_deref(), Some("Original Title"));
        assert!(restored.has_image);
        assert!(!restored.failed);

        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn detail_meta_freshness_survives_restart_but_not_expiry_or_clock_rollback() {
        let started = 1_700_000_000;
        assert!(is_detail_meta_fresh(started - 5, started + 10));
        assert!(is_detail_meta_fresh(started, started));
        assert!(is_detail_meta_fresh(
            started,
            started + LINK_PREVIEW_FRESH_TTL_SECS - 1
        ));
        assert!(!is_detail_meta_fresh(
            started,
            started + LINK_PREVIEW_FRESH_TTL_SECS
        ));
        assert!(!is_detail_meta_fresh(started + 1, started));
    }

    #[test]
    fn title_only_never_borrows_a_homepage_cover() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let root = std::env::temp_dir().join(format!("nami-title-{}", uuid::Uuid::new_v4()));
        let server = std::thread::spawn(move || {
            let mut paths = Vec::new();
            for conn in listener.incoming() {
                let mut stream = conn.unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                if path == "/end" {
                    break;
                }
                let body = if path == "/" {
                    "<head><title>Home</title><meta property='og:image' content='/brand.png'></head>"
                } else {
                    "<head><title>Dashboard</title></head>"
                };
                paths.push(path);
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
            }
            paths
        });
        let view = |path: &str| {
            let url = Url::parse(&format!("http://{addr}{path}")).unwrap();
            tauri::async_runtime::block_on(fetch_detail_stage1(
                url.clone(),
                &meta_url_hash(&url),
                &root,
                &SystemProxyConfig::default(),
                &loopback_policy(),
            ))
        };
        let article = view("/dashboard");
        let explicit = view("/");
        TcpStream::connect(addr)
            .unwrap()
            .write_all(b"GET /end HTTP/1.1\r\n\r\n")
            .unwrap();
        let paths = server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(paths, ["/dashboard", "/"]);
        assert_eq!(article.meta.title.as_deref(), Some("Dashboard"));
        assert!(article.meta.pending_image_candidates.is_empty());
        assert_eq!(explicit.meta.title.as_deref(), Some("Home"));
        assert_eq!(explicit.meta.pending_image_candidates.len(), 1);
    }

    #[test]
    fn expired_cover_at_same_url_is_replaced_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let resource = CoverImageCandidate::primary(format!("http://{addr}/cover.png"));
        let hash = cover_candidate_hash(&resource);
        let root = std::env::temp_dir().join(format!("nami-stale-{}", uuid::Uuid::new_v4()));
        let path = root.join("images").join(format!("{hash}.img"));
        write_atomic_file(&root.join("images"), &format!("{hash}.img"), b"old").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(8 * 86400))
            .unwrap();
        let server = std::thread::spawn(move || {
            let mut hits = 0;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let (path, _) = read_mock_http_request(&mut stream);
                if path == "/end" {
                    break;
                }
                hits += 1;
                let bytes = make_rgba_png(200, 120, 255);
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len()).unwrap();
                stream.write_all(&bytes).unwrap();
            }
            hits
        });
        for _ in 0..2 {
            let out = tauri::async_runtime::block_on(fetch_and_store_cover_image(
                std::slice::from_ref(&resource),
                &Url::parse(&format!("http://{addr}/post")).unwrap(),
                &root,
                &SystemProxyConfig::default(),
                None,
                &loopback_policy(),
            ));
            assert_eq!(out, CoverFetchOutcome::Saved(hash.clone()));
        }
        TcpStream::connect(addr)
            .unwrap()
            .write_all(b"GET /end HTTP/1.1\r\n\r\n")
            .unwrap();
        let bytes = std::fs::read(path).unwrap();
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(server.join().unwrap(), 1);
        assert!(detect_raster_mime(&bytes).is_some());
    }

    #[test]
    fn lookup_cached_detail_preview_covers_fresh_stale_negative_missing_stage2_and_invalidation() {
        let root = std::env::temp_dir().join(format!("nami-lookup-lp-{}", uuid::Uuid::new_v4()));
        let policy = FetchPolicy::default();
        let now = 2_000_000u64;
        let write_meta = |url: &str, meta: &CachedMeta| {
            let parsed = prepare_preview_url(url, &policy).unwrap();
            let hash = meta_url_hash(&parsed);
            write_atomic_file(
                &root.join("meta"),
                &format!("{hash}.json"),
                &serde_json::to_vec(meta).unwrap(),
            )
            .unwrap();
            hash
        };

        // 1. Disk miss returns None.
        assert!(
            lookup_cached_detail_preview_in(&root, "https://example.org/miss", now, &policy)
                .is_none()
        );

        // 2. Fresh hit with cover image returns preview without needs_refresh.
        let cover_hash = "a".repeat(64);
        write_atomic_file(
            &root.join("images"),
            &format!("{cover_hash}.img"),
            &make_rgba_png(120, 64, 255),
        )
        .unwrap();
        write_meta(
            "https://www.npmjs.com/",
            &CachedMeta {
                version: META_CACHE_VERSION,
                title: Some("npm | Home".into()),
                final_url: None,
                image_hash: Some(cover_hash.clone()),
                has_image: true,
                fetched_at_secs: now - 100,
                ..CachedMeta::default()
            },
        );
        let fresh_cover =
            lookup_cached_detail_preview_in(&root, "https://www.npmjs.com/", now, &policy).unwrap();
        assert!(!fresh_cover.needs_refresh);
        assert_eq!(fresh_cover.preview.title.as_deref(), Some("npm | Home"));
        assert!(fresh_cover
            .preview
            .image_url
            .as_deref()
            .is_some_and(|u| u.contains(&cover_hash)));
        assert_eq!(
            fresh_cover.preview.cache_ttl_secs,
            LINK_PREVIEW_FRESH_TTL_SECS - 100
        );

        // 3. Fresh hit without cover image (title only) also serves immediately without refresh.
        write_meta(
            "https://news.ycombinator.com/",
            &CachedMeta {
                version: META_CACHE_VERSION,
                title: Some("Hacker News".into()),
                has_image: false,
                fetched_at_secs: now - 60,
                ..CachedMeta::default()
            },
        );
        let fresh_text =
            lookup_cached_detail_preview_in(&root, "https://news.ycombinator.com/", now, &policy)
                .unwrap();
        assert!(!fresh_text.needs_refresh);
        assert_eq!(fresh_text.preview.title.as_deref(), Some("Hacker News"));
        assert!(fresh_text.preview.image_url.is_none());

        // 4. Fresh negative cache serves empty preview without refresh; expired negative cache returns None.
        write_meta(
            "https://example.org/neg-fresh",
            &CachedMeta {
                version: META_CACHE_VERSION,
                failed: true,
                negative_ttl_secs: NEGATIVE_TRANSIENT_TTL_SECS,
                fetched_at_secs: now - 30,
                ..CachedMeta::default()
            },
        );
        let neg_fresh =
            lookup_cached_detail_preview_in(&root, "https://example.org/neg-fresh", now, &policy)
                .unwrap();
        assert!(!neg_fresh.needs_refresh);
        assert!(neg_fresh.preview.title.is_none());
        assert_eq!(
            neg_fresh.preview.cache_ttl_secs,
            NEGATIVE_TRANSIENT_TTL_SECS - 30
        );

        write_meta(
            "https://example.org/neg-expired",
            &CachedMeta {
                version: META_CACHE_VERSION,
                failed: true,
                negative_ttl_secs: NEGATIVE_TRANSIENT_TTL_SECS,
                fetched_at_secs: now - NEGATIVE_TRANSIENT_TTL_SECS - 1,
                ..CachedMeta::default()
            },
        );
        assert!(lookup_cached_detail_preview_in(
            &root,
            "https://example.org/neg-expired",
            now,
            &policy
        )
        .is_none());

        // 5. Stale positive cache keeps title & image for instant render, marks needs_refresh with TTL 0.
        write_meta(
            "https://example.org/stale",
            &CachedMeta {
                version: META_CACHE_VERSION,
                title: Some("Stale Title".into()),
                image_hash: Some(cover_hash),
                has_image: true,
                fetched_at_secs: now - LINK_PREVIEW_FRESH_TTL_SECS - 10,
                ..CachedMeta::default()
            },
        );
        let stale =
            lookup_cached_detail_preview_in(&root, "https://example.org/stale", now, &policy)
                .unwrap();
        assert!(stale.needs_refresh);
        assert_eq!(stale.preview.title.as_deref(), Some("Stale Title"));
        assert!(stale.preview.image_url.is_some());
        assert_eq!(stale.preview.cache_ttl_secs, 0);

        // 6. Missing cover image file strips image_url, keeps title, and marks needs_refresh.
        write_meta(
            "https://example.org/missing-img",
            &CachedMeta {
                version: META_CACHE_VERSION,
                title: Some("Missing Cover".into()),
                image_hash: Some("b".repeat(64)),
                has_image: true,
                fetched_at_secs: now - 10,
                ..CachedMeta::default()
            },
        );
        let missing_img =
            lookup_cached_detail_preview_in(&root, "https://example.org/missing-img", now, &policy)
                .unwrap();
        assert!(missing_img.needs_refresh);
        assert_eq!(missing_img.preview.title.as_deref(), Some("Missing Cover"));
        assert!(missing_img.preview.image_url.is_none());
        assert_eq!(missing_img.preview.cache_ttl_secs, 0);

        // 7. Pending Stage 2 cover keeps title and marks needs_refresh with TTL 0.
        write_meta(
            "https://example.org/stage2",
            &CachedMeta {
                version: META_CACHE_VERSION,
                title: Some("Pending Cover".into()),
                has_image: false,
                resolved_url: Some("https://example.org/stage2".into()),
                pending_image_candidates: vec![CoverImageCandidate::primary(
                    "https://example.org/og.png".into(),
                )],
                fetched_at_secs: now - 10,
                ..CachedMeta::default()
            },
        );
        let stage2 =
            lookup_cached_detail_preview_in(&root, "https://example.org/stage2", now, &policy)
                .unwrap();
        assert!(stage2.needs_refresh);
        assert_eq!(stage2.preview.title.as_deref(), Some("Pending Cover"));
        assert_eq!(stage2.preview.cache_ttl_secs, 0);

        // 8. Invalidated cache ticket returns None even when disk files exist.
        let runtime = LinkPreviewRuntime::default();
        let ticket = runtime.cache_ticket();
        let _guard = runtime.cache_writes.invalidate();
        drop(_guard);
        assert!(lookup_cached_detail_preview(&root, "https://www.npmjs.com/", &ticket).is_none());

        let _ = std::fs::remove_dir_all(root);
    }
}
