import { useCallback, useSyncExternalStore } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { isRestrictedIpv4Address } from './smartNetwork';

export type FaviconStatus = 'idle' | 'loading' | 'ready' | 'missing';

export interface LinkPreviewData {
  title: string | null;
  imageUrl: string | null;
  finalUrl?: string | null;
  imagePending?: boolean;
}

export interface LinkPreviewUpdatedPayload {
  recordId: string;
  originUrl?: string;
  title: string | null;
  imageUrl: string | null;
  finalUrl?: string | null;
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
  };
}

interface FaviconPrefetchResult {
  ready: string[];
  missing: string[];
}

export const LINK_PREVIEW_DWELL_MS = 180;
const FAVICON_BATCH_DELAY_MS = 80;
const MAX_FAVICON_SESSION_CACHE = 128;
const MAX_DETAIL_LINK_PREVIEW_CACHE = 8;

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

export function mediaFaviconUrl(host: string, epoch = 0): string {
  const base = typeof window !== 'undefined'
    && window.location.protocol === 'http:'
    && window.location.hostname.endsWith('.localhost')
    ? 'http://nami-media.localhost'
    : 'nami-media://localhost';
  const suffix = epoch > 0 ? `?v=${epoch}` : '';
  return `${base}/favicon/${encodeURIComponent(host)}${suffix}`;
}

const faviconStatusCache = new Map<string, FaviconStatus>();
const faviconListeners = new Map<string, Set<() => void>>();
const pendingBatch = new Set<string>();
let batchTimer: number | null = null;
let faviconEpoch = 0;

function notifyHost(host: string) {
  const listeners = faviconListeners.get(host);
  if (!listeners) return;
  for (const listener of listeners) listener();
}

function notifyAllHosts() {
  for (const listeners of faviconListeners.values()) {
    for (const listener of listeners) listener();
  }
}

function setHostStatus(host: string, status: FaviconStatus) {
  const prev = faviconStatusCache.get(host);
  if (prev === status) return;
  faviconStatusCache.delete(host);
  faviconStatusCache.set(host, status);
  if (faviconStatusCache.size > MAX_FAVICON_SESSION_CACHE) {
    const oldest = faviconStatusCache.keys().next().value;
    if (oldest !== undefined) faviconStatusCache.delete(oldest);
  }
  notifyHost(host);
}

function flushFaviconBatch() {
  batchTimer = null;
  if (pendingBatch.size === 0) return;
  const hosts = Array.from(pendingBatch);
  pendingBatch.clear();
  const epochAtSend = faviconEpoch;
  void invoke<FaviconPrefetchResult>('clipboard_link_favicons_prefetch', { hosts })
    .then((result) => {
      if (epochAtSend !== faviconEpoch) return;
      for (const host of result?.ready ?? []) setHostStatus(host, 'ready');
      for (const host of result?.missing ?? []) setHostStatus(host, 'missing');
    })
    .catch(() => {
      if (epochAtSend !== faviconEpoch) return;
      for (const host of hosts) {
        if (faviconStatusCache.get(host) === 'loading') {
          setHostStatus(host, 'missing');
        }
      }
    });
}

function getCachedHostStatus(host: string): FaviconStatus | undefined {
  const status = faviconStatusCache.get(host);
  if (status !== undefined) {
    faviconStatusCache.delete(host);
    faviconStatusCache.set(host, status);
  }
  return status;
}

export function requestFavicon(host: string) {
  const current = getCachedHostStatus(host);
  if (current === 'ready' || current === 'missing' || current === 'loading') return;
  setHostStatus(host, 'loading');
  pendingBatch.add(host);
  if (batchTimer === null && typeof window !== 'undefined') {
    batchTimer = window.setTimeout(flushFaviconBatch, FAVICON_BATCH_DELAY_MS);
  }
}

export function applyFaviconUpdate(host: string, ready: boolean) {
  setHostStatus(host, ready ? 'ready' : 'missing');
}

export function markFaviconFailed(host: string) {
  setHostStatus(host, 'missing');
}

export function getFaviconEpoch(): number {
  return faviconEpoch;
}

export function resetFaviconSessionCache(bumpEpoch = false) {
  if (batchTimer !== null && typeof window !== 'undefined') {
    window.clearTimeout(batchTimer);
    batchTimer = null;
  }
  pendingBatch.clear();
  if (bumpEpoch) faviconEpoch += 1;
  if (faviconStatusCache.size > 0 || bumpEpoch) {
    faviconStatusCache.clear();
    notifyAllHosts();
  }
}

const NOOP_UNSUBSCRIBE = () => {};
const NOOP_SUBSCRIBE = () => NOOP_UNSUBSCRIBE;
const IDLE_SNAPSHOT = (): FaviconStatus => 'idle';

export function useFaviconStatus(host: string | null): FaviconStatus {
  const subscribe = useCallback((listener: () => void) => {
    if (!host) return NOOP_UNSUBSCRIBE;
    let set = faviconListeners.get(host);
    if (!set) {
      set = new Set();
      faviconListeners.set(host, set);
    }
    set.add(listener);
    return () => {
      const current = faviconListeners.get(host);
      if (!current) return;
      current.delete(listener);
      if (current.size === 0) faviconListeners.delete(host);
    };
  }, [host]);

  const getSnapshot = useCallback(
    () => (host ? getCachedHostStatus(host) ?? 'idle' : 'idle'),
    [host],
  );

  return useSyncExternalStore(
    host ? subscribe : NOOP_SUBSCRIBE,
    host ? getSnapshot : IDLE_SNAPSHOT,
    IDLE_SNAPSHOT,
  );
}

const detailLinkPreviewCache = new Map<string, LinkPreviewData>();

export function getCachedDetailLinkPreview(key: string): LinkPreviewData | undefined {
  const value = detailLinkPreviewCache.get(key);
  if (value === undefined) return undefined;
  detailLinkPreviewCache.delete(key);
  detailLinkPreviewCache.set(key, value);
  return value;
}

export function putCachedDetailLinkPreview(key: string, value: LinkPreviewData) {
  detailLinkPreviewCache.delete(key);
  detailLinkPreviewCache.set(key, value);
  if (detailLinkPreviewCache.size > MAX_DETAIL_LINK_PREVIEW_CACHE) {
    const oldest = detailLinkPreviewCache.keys().next().value;
    if (oldest !== undefined) detailLinkPreviewCache.delete(oldest);
  }
}

export function clearDetailLinkPreviewCache() {
  detailLinkPreviewCache.clear();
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
