import { useCallback, useSyncExternalStore } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { isRestrictedIpv4Address } from './smartNetwork';

export type FaviconStatus = 'idle' | 'loading' | 'ready' | 'missing';

export interface LinkPreviewData {
  title: string | null;
  imageUrl: string | null;
  finalUrl?: string | null;
  imagePending?: boolean;
  cacheTtlSecs?: number;
}

export interface LinkPreviewUpdatedPayload extends LinkPreviewData {
  recordId: string;
  originUrl?: string;
  requestId?: number;
}

export function normalizeLinkPreviewData(
  raw: Partial<LinkPreviewData> | null | undefined,
  imagePending = false,
): LinkPreviewData {
  return {
    title: typeof raw?.title === 'string' && raw.title.trim() ? raw.title.trim() : null,
    imageUrl: typeof raw?.imageUrl === 'string' && raw.imageUrl ? raw.imageUrl : null,
    finalUrl: typeof raw?.finalUrl === 'string' && raw.finalUrl.trim() ? raw.finalUrl.trim() : null,
    imagePending,
    ...(typeof raw?.cacheTtlSecs === 'number' && Number.isFinite(raw.cacheTtlSecs)
      ? { cacheTtlSecs: Math.max(0, raw.cacheTtlSecs) } : {}),
  };
}

interface FaviconPrefetchResult {
  ready: string[];
  missing: string[];
  ttlSecs?: Record<string, number>;
}

export const LINK_PREVIEW_LOADING_DELAY_MS = 16;
const FAVICON_BATCH_DELAY_MS = 16;
const FAVICON_READY_TTL_MS = 14 * 24 * 60 * 60 * 1000;
const FAVICON_MISSING_TTL_MS = 15 * 60 * 1000;
const FAVICON_IPC_TIMEOUT_MS = 12_000;
// Allow three backend workers to drain a full batch of 12-second jobs.
const FAVICON_LOADING_TIMEOUT_MS = 100_000;
const MAX_FAVICON_BATCH = 24;
const MAX_FAVICON_SESSION_CACHE = 128;
const MAX_DETAIL_LINK_PREVIEW_CACHE = 64;
const DETAIL_READY_TTL_SECS = 24 * 60 * 60;
export const DETAIL_RETRY_TTL_SECS = 3 * 60;

export function canonicalFaviconHost(rawHost: string): string | null {
  let host = rawHost.trim().toLowerCase();
  if (!host) return null;
  if (host.startsWith('[')) {
    // Reject IPv6 literals for favicon prefetching on the client side; backend validates strictly too.
    return null;
  }
  const colon = host.indexOf(':');
  if (colon !== -1) host = host.slice(0, colon);
  host = host.replace(/\.+$/, '');
  if (!host || host.length > 253 || !host.includes('.')) return null;
  if (
    host === 'localhost'
    || host.endsWith('.localhost')
    || host.endsWith('.local')
    || host.endsWith('.internal')
    || host.endsWith('.arpa')
    || host.endsWith('.localdomain')
    || host.endsWith('.test')
    || host.endsWith('.invalid')
  ) {
    return null;
  }
  if (isRestrictedIpv4Address(host)) return null;
  if (host === 'youtu.be') return 'youtube.com';
  return host;
}

export function mediaFaviconUrl(host: string, epoch = 0, revision = 0): string {
  const base = typeof window !== 'undefined'
    && window.location.protocol === 'http:'
    && window.location.hostname.endsWith('.localhost')
    ? 'http://nami-media.localhost'
    : 'nami-media://localhost';
  const version = epoch === 0 && revision === 0
    ? ''
    : revision === 0
      ? `?v=${epoch}`
      : `?v=${epoch}-${revision}`;
  return `${base}/favicon/${encodeURIComponent(host)}${version}`;
}

type CachedFavicon = {
  status: 'ready' | 'missing';
  expiresAt: number;
  revision: number;
};
const faviconCache = new Map<string, CachedFavicon>();
const faviconListeners = new Map<string, Set<() => void>>();
const pendingBatch = new Map<string, boolean>();
const loadingHosts = new Map<string, number>();
let batchTimer: number | null = null;
let ipcTimer: number | null = null;
let faviconEpoch = 0;

function notifyHost(host: string) {
  for (const listener of faviconListeners.get(host) ?? []) listener();
}

function getHostStatus(host: string): FaviconStatus {
  if (loadingHosts.has(host) || pendingBatch.has(host)) return 'loading';
  const entry = faviconCache.get(host);
  return entry && Date.now() < entry.expiresAt ? entry.status : 'idle';
}

function cacheFavicon(host: string, status: CachedFavicon['status'], updated = false, ttlSecs?: number) {
  const previous = faviconCache.get(host);
  const revision = (previous?.revision ?? 0) + (updated || (status === 'ready' && previous?.status === 'missing') ? 1 : 0);
  const limit = status === 'ready' ? FAVICON_READY_TTL_MS : FAVICON_MISSING_TTL_MS;
  faviconCache.delete(host);
  faviconCache.set(host, {
    status,
    expiresAt: Date.now() + (ttlSecs && ttlSecs > 0 ? Math.min(limit, ttlSecs * 1000) : limit),
    revision,
  });
  if (faviconCache.size > MAX_FAVICON_SESSION_CACHE) {
    const oldest = faviconCache.keys().next().value;
    if (oldest !== undefined) faviconCache.delete(oldest);
  }
}

function finishFavicon(host: string, status: CachedFavicon['status'], updated = false, ttlSecs?: number) {
  const timer = loadingHosts.get(host);
  if (timer !== undefined) window.clearTimeout(timer);
  loadingHosts.delete(host);
  pendingBatch.delete(host);
  cacheFavicon(host, status, updated, ttlSecs);
  notifyHost(host);
  scheduleFaviconBatch();
}

function scheduleFaviconBatch() {
  if (batchTimer !== null || ipcTimer !== null || pendingBatch.size === 0 || loadingHosts.size >= MAX_FAVICON_BATCH) return;
  batchTimer = window.setTimeout(flushFaviconBatch, FAVICON_BATCH_DELAY_MS);
}

function flushFaviconBatch() {
  batchTimer = null;
  const sent = new Map<string, number>();
  for (const [host, retry] of pendingBatch) {
    if (loadingHosts.size >= MAX_FAVICON_BATCH) break;
    pendingBatch.delete(host);
    const timeout = window.setTimeout(() => {
      if (!retry && faviconListeners.has(host) && pendingBatch.size < MAX_FAVICON_SESSION_CACHE) {
        loadingHosts.delete(host);
        pendingBatch.set(host, true);
        scheduleFaviconBatch();
      } else {
        finishFavicon(host, 'missing');
      }
    }, FAVICON_LOADING_TIMEOUT_MS);
    loadingHosts.set(host, timeout);
    sent.set(host, timeout);
  }
  if (sent.size === 0) return;

  const stillLoading = (host: string) => sent.has(host) && loadingHosts.get(host) === sent.get(host);
  const finishBatch = (result?: FaviconPrefetchResult) => {
    if (ipcTimer !== timeout) return;
    window.clearTimeout(timeout);
    ipcTimer = null;
    if (result) {
      for (const host of result.ready ?? []) {
        if (stillLoading(host)) finishFavicon(host, 'ready', false, result.ttlSecs?.[host]);
      }
      for (const host of result.missing ?? []) {
        if (stillLoading(host)) finishFavicon(host, 'missing', false, result.ttlSecs?.[host]);
      }
    } else {
      for (const host of sent.keys()) {
        if (stillLoading(host)) finishFavicon(host, 'missing');
      }
    }
    scheduleFaviconBatch();
  };
  const timeout = window.setTimeout(finishBatch, FAVICON_IPC_TIMEOUT_MS);
  ipcTimer = timeout;
  void invoke<FaviconPrefetchResult>('clipboard_link_favicons_prefetch', { hosts: [...sent.keys()] })
    .then(finishBatch, () => finishBatch());
}

export function requestFavicon(host: string) {
  if (getHostStatus(host) !== 'idle' || pendingBatch.size >= MAX_FAVICON_SESSION_CACHE) return;
  pendingBatch.set(host, false);
  notifyHost(host);
  scheduleFaviconBatch();
}

export function applyFaviconUpdate(host: string, ready: boolean, updated = false) {
  const cached = faviconCache.get(host);
  if (loadingHosts.has(host) || (ready && cached && (updated || cached.status === 'missing'))) {
    finishFavicon(host, ready ? 'ready' : 'missing', updated);
  }
}

export function markFaviconFailed(host: string, epoch: number, revision: number) {
  const entry = faviconCache.get(host);
  if (epoch !== faviconEpoch || !entry || revision !== entry.revision || getHostStatus(host) !== 'ready') return;
  finishFavicon(host, 'missing');
}

export function getFaviconEpoch(): number {
  return faviconEpoch;
}

export function getFaviconRevision(host: string): number {
  return faviconCache.get(host)?.revision ?? 0;
}

function clearFaviconQueue() {
  if (ipcTimer !== null) window.clearTimeout(ipcTimer);
  ipcTimer = null;
  if (batchTimer !== null) window.clearTimeout(batchTimer);
  batchTimer = null;
  pendingBatch.clear();
  for (const timer of loadingHosts.values()) window.clearTimeout(timer);
  loadingHosts.clear();
}

function notifyAllHosts() {
  for (const host of faviconListeners.keys()) notifyHost(host);
}

export function pruneExpiredLinkPreviewCaches(now = Date.now()): number {
  let removed = 0;
  for (const [host, entry] of faviconCache) {
    if (entry.expiresAt <= now) {
      faviconCache.delete(host);
      removed += 1;
    }
  }
  for (const [key, entry] of detailLinkPreviewCache) {
    if (entry.expiresAt <= now) {
      detailLinkPreviewCache.delete(key);
      removed += 1;
    }
  }
  return removed;
}

export function hibernateFaviconSessionCache() {
  clearFaviconQueue();
  pruneExpiredLinkPreviewCaches();
  notifyAllHosts();
}

export function resetFaviconSessionCache(bumpEpoch = false) {
  clearFaviconQueue();
  faviconCache.clear();
  if (bumpEpoch) faviconEpoch += 1;
  notifyAllHosts();
}

const NOOP_UNSUBSCRIBE = () => {};
const NOOP_SUBSCRIBE = () => NOOP_UNSUBSCRIBE;
const IDLE_SNAPSHOT = (): FaviconStatus => 'idle';
const ZERO_SNAPSHOT = (): number => 0;

function subscribeHost(host: string | null, listener: () => void): () => void {
  if (!host) return NOOP_UNSUBSCRIBE;
  let set = faviconListeners.get(host);
  if (!set) {
    const cached = faviconCache.get(host);
    if (cached) {
      faviconCache.delete(host);
      faviconCache.set(host, cached);
    }
    set = new Set();
    faviconListeners.set(host, set);
  }
  set.add(listener);
  return () => {
    const current = faviconListeners.get(host);
    if (!current) return;
    current.delete(listener);
    if (current.size === 0) {
      faviconListeners.delete(host);
      pendingBatch.delete(host);
    }
  };
}

export function useFaviconStatus(host: string | null): FaviconStatus {
  const subscribe = useCallback((listener: () => void) => subscribeHost(host, listener), [host]);

  const getSnapshot = useCallback(
    () => (host ? getHostStatus(host) : 'idle'),
    [host],
  );

  return useSyncExternalStore(
    host ? subscribe : NOOP_SUBSCRIBE,
    host ? getSnapshot : IDLE_SNAPSHOT,
    IDLE_SNAPSHOT,
  );
}

export function useFaviconRevision(host: string | null): number {
  const subscribe = useCallback((listener: () => void) => subscribeHost(host, listener), [host]);

  const getSnapshot = useCallback(
    () => (host ? getFaviconRevision(host) : 0),
    [host],
  );

  return useSyncExternalStore(
    host ? subscribe : NOOP_SUBSCRIBE,
    host ? getSnapshot : ZERO_SNAPSHOT,
    ZERO_SNAPSHOT,
  );
}

const detailLinkPreviewCache = new Map<string, { data: LinkPreviewData; expiresAt: number }>();
const linkPreviewCoverSizeCache = new Map<string, { width: number; height: number }>();

export function getCachedLinkPreviewCoverSize(src: string): { width: number; height: number } | undefined {
  const value = linkPreviewCoverSizeCache.get(src);
  if (value === undefined) return undefined;
  linkPreviewCoverSizeCache.delete(src);
  linkPreviewCoverSizeCache.set(src, value);
  return value;
}

export function putCachedLinkPreviewCoverSize(src: string, width: number, height: number) {
  if (!src || !Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) return;
  linkPreviewCoverSizeCache.delete(src);
  linkPreviewCoverSizeCache.set(src, { width, height });
  if (linkPreviewCoverSizeCache.size > MAX_DETAIL_LINK_PREVIEW_CACHE) {
    const oldest = linkPreviewCoverSizeCache.keys().next().value;
    if (oldest !== undefined) linkPreviewCoverSizeCache.delete(oldest);
  }
}

export function getCachedDetailLinkPreview(key: string): LinkPreviewData | undefined {
  const value = detailLinkPreviewCache.get(key);
  if (value === undefined) return undefined;
  detailLinkPreviewCache.delete(key);
  if (Date.now() >= value.expiresAt) return undefined;
  detailLinkPreviewCache.set(key, value);
  return value.data;
}

export function putCachedDetailLinkPreview(key: string, value: LinkPreviewData) {
  detailLinkPreviewCache.delete(key);
  const fallback = value.title || value.imageUrl || value.finalUrl ? DETAIL_READY_TTL_SECS : DETAIL_RETRY_TTL_SECS;
  const ttlSecs = Math.min(value.cacheTtlSecs ?? fallback, DETAIL_READY_TTL_SECS);
  if (ttlSecs <= 0 || value.imagePending) return;
  detailLinkPreviewCache.set(key, { data: value, expiresAt: Date.now() + ttlSecs * 1000 });
  if (detailLinkPreviewCache.size > MAX_DETAIL_LINK_PREVIEW_CACHE) {
    const oldest = detailLinkPreviewCache.keys().next().value;
    if (oldest !== undefined) detailLinkPreviewCache.delete(oldest);
  }
}

export function clearDetailLinkPreviewCache() {
  detailLinkPreviewCache.clear();
  linkPreviewCoverSizeCache.clear();
}

export function evictDetailLinkPreviewCacheByRecordId(recordId: string) {
  if (!recordId) return;
  const needle = `${recordId}:`;
  for (const key of detailLinkPreviewCache.keys()) {
    const firstColon = key.indexOf(':');
    if (firstColon !== -1 && key.startsWith(needle, firstColon + 1)) {
      detailLinkPreviewCache.delete(key);
    }
  }
}
