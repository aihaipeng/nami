import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type ComponentPropsWithoutRef, type CSSProperties, type RefObject, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { File, Folder, Image } from 'lucide-react';
import { ActivityBeam } from '../shared/ActivityBeam';
import { DEFAULT_CLIPBOARD_IMAGE_HEIGHT } from '../shared/clipboardShortcuts';
import { translator, type Translate } from '../shared/i18n';
import { releaseImagePaletteCanvas } from './imagePalette';
import { splitMiddleTruncate, stripUnsafeTitleScalars } from './previewText';
import type { ClipboardRecord } from './useClipboard';

const fallbackTranslate = translator('en');

export interface FileEntry {
  path: string;
  name: string;
  exists: boolean;
  isDir: boolean;
  isImage: boolean;
  previewable?: boolean;
  textPreviewable?: boolean;
  accessDenied?: boolean;
  mtimeMs?: number;
  iconDataUrl: string | null;
}
export interface FilesPreviewIcon { isDir: boolean; exists: boolean; iconDataUrl: string | null }
export interface FilesPreviewPayload { entries: FileEntry[]; totalCount: number; hasFiles: boolean; hasFolders: boolean; stackIcons?: FilesPreviewIcon[] }
export type FilesIconKind = 'file' | 'folder' | 'files' | 'folders' | 'mixed';
type FilesPreviewResponse = FilesPreviewPayload | FileEntry[];
export const IMAGE_HIBERNATE_MS = 3_000;

const MAX_FILES_PREVIEW_CACHE = 16;
const FILES_PREVIEW_CACHE_TTL_MS = 10 * 60 * 1000;
const MAX_WARM_IMAGE_URLS = 16;
const FAST_SCROLL_GAP_MS = 90;
const FAST_SCROLL_COOLDOWN_MS = 110;
const FAST_SCROLL_IMAGE_DEFER_MS = 60;
const filesPreviewCache = new Map<string, { payload: FilesPreviewPayload; expiresAt: number }>();
const filesPreviewInvalidationListeners = new Map<string, Set<() => void>>();
const warmImageUrls = new Map<string, string>();
let lastListScrollAt = 0;
let fastScrollUntil = 0;

function readScrollClock() {
  const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
  if (now < lastListScrollAt) {
    lastListScrollAt = 0;
    fastScrollUntil = 0;
  }
  return now;
}

export function notifyClipboardListScroll() {
  const now = readScrollClock();
  if (lastListScrollAt > 0 && now - lastListScrollAt <= FAST_SCROLL_GAP_MS) {
    fastScrollUntil = now + FAST_SCROLL_COOLDOWN_MS;
  }
  lastListScrollAt = now;
}

function isFastScrolling() {
  return readScrollClock() < fastScrollUntil;
}

function releaseImgElement(img: HTMLImageElement | null) {
  if (!img) return;
  // Never assign `img.src = ''`: in HTML/WebKit an empty string resolves against document.baseURI
  // and fires a bogus fetch of index.html on every virtualized row unmount.
  img.removeAttribute('src');
}

// Per WebView. Only the first <img> for an exact URL starts a cold load; followers
// use the same cacheable protocol URL after it succeeds. No extra fetch or bitmap cache.
const MAX_LIST_IMAGE_LOADS = 2;
const MAX_PENDING_LIST_URLS = 16;
const MAX_LIST_JOBS = MAX_LIST_IMAGE_LOADS + MAX_PENDING_LIST_URLS;
type ImageJob = { leader?: HTMLImageElement; images: Set<HTMLImageElement> };
const listJobs = new Map<string, ImageJob>();
let runningListLoads = 0;
let hasBlockedImages = false;
let retryScheduled = false;

function showListImage(img: HTMLImageElement, url: string) {
  img.style.visibility = '';
  img.src = url;
}

function pumpListImages() {
  for (const [url, job] of listJobs) {
    if (runningListLoads >= MAX_LIST_IMAGE_LOADS) break;
    if (job.leader) continue;
    const leader = job.images.values().next().value!;
    job.leader = leader;
    runningListLoads++;
    showListImage(leader, url);
  }
}

function scheduleListRefill() {
  if (retryScheduled) return;
  retryScheduled = true;
  // Wait for all rows leaving in the same React commit before promoting a queued image.
  queueMicrotask(() => {
    pumpListImages();
    // Overflow stays on mounted elements, not in a second queue of jobs or retry timers.
    if (hasBlockedImages && listJobs.size < MAX_LIST_JOBS) {
      hasBlockedImages = false;
      for (const img of document.querySelectorAll<HTMLImageElement>('img[data-thumb-blocked]')) {
        const url = img.dataset.thumbBlocked!;
        if (listJobs.has(url) || listJobs.size < MAX_LIST_JOBS) requestListImage(img, url);
        else hasBlockedImages = true;
      }
    }
    retryScheduled = false;
  });
}

function requestListImage(img: HTMLImageElement, src: string) {
  img.removeAttribute('data-thumb-blocked');
  if (img.getAttribute('src') === src) return;
  let job = listJobs.get(src);
  if (!job) {
    if (listJobs.size >= MAX_LIST_JOBS) {
      hasBlockedImages = true;
      img.dataset.thumbBlocked = src;
      return;
    }
    job = { images: new Set() };
    listJobs.set(src, job);
  }
  job.images.add(img);
  pumpListImages();
}

function leaveListImage(img: HTMLImageElement, src: string, unmount: boolean) {
  img.removeAttribute('data-thumb-blocked');
  const job = listJobs.get(src);
  if (!job || (!unmount && job.leader === img) || !job.images.delete(img)) return;
  if (job.leader === img) {
    job.leader = undefined;
    runningListLoads--;
  }
  if (!job.images.size) listJobs.delete(src);
  scheduleListRefill();
}

type ListImageProps = ComponentPropsWithoutRef<'img'> & {
  src: string; visible: boolean; imgRef: RefObject<HTMLImageElement | null>;
};

function PreviewImage({ detailScope, visible, imgRef, ...props }: ListImageProps & { detailScope: boolean }) {
  return detailScope ? <img ref={imgRef} {...props} /> : <ListImage visible={visible} imgRef={imgRef} {...props} />;
}

function ListImage({ src, visible, imgRef, ...props }: ListImageProps) {
  useLayoutEffect(() => {
    const img = imgRef.current!;
    img.style.visibility = 'hidden';
    function finish(event: Event) {
      const job = listJobs.get(src);
      if (job?.leader !== img || img.getAttribute('src') !== src) return;
      listJobs.delete(src);
      runningListLoads--;
      for (const follower of job.images) {
        if (follower === img) continue;
        if (event.type === 'load') showListImage(follower, src);
        else follower.dispatchEvent(new Event('error'));
      }
      scheduleListRefill();
    }
    img.addEventListener('load', finish);
    img.addEventListener('error', finish);
    return () => {
      img.removeEventListener('load', finish);
      img.removeEventListener('error', finish);
      releaseImgElement(img);
      leaveListImage(img, src, true);
    };
  }, [src, imgRef]);
  useLayoutEffect(() => {
    const img = imgRef.current!;
    if (visible) requestListImage(img, src);
    else leaveListImage(img, src, false);
  }, [src, visible, imgRef]);
  return <img ref={imgRef} {...props} />;
}

export function invalidateFilesPreview(recordId: string) {
  const prefix = `${recordId}:`;
  for (const key of [...filesPreviewCache.keys()]) {
    if (key.startsWith(prefix)) filesPreviewCache.delete(key);
  }
  const listeners = filesPreviewInvalidationListeners.get(recordId);
  if (!listeners) return;
  for (const listener of [...listeners]) listener();
}

export function invalidateAllFilesPreviews() {
  filesPreviewCache.clear();
  for (const key of [...warmImageUrls.keys()]) {
    if (key.includes(':file-thumb-sq44')) warmImageUrls.delete(key);
  }
  for (const listeners of [...filesPreviewInvalidationListeners.values()]) {
    for (const listener of [...listeners]) listener();
  }
}

function normalizeFilesPreview(value: FilesPreviewResponse): FilesPreviewPayload {
  if (Array.isArray(value)) {
    return {
      entries: value,
      totalCount: value.length,
      hasFiles: value.some((entry) => !entry.isDir),
      hasFolders: value.some((entry) => entry.isDir),
    };
  }
  return value;
}

export function resolveFilesIconKind(
  payload: Pick<FilesPreviewPayload, 'entries' | 'totalCount' | 'hasFiles' | 'hasFolders'>,
): FilesIconKind {
  const count = Math.max(payload.totalCount, payload.entries.length);
  const hasFiles = payload.hasFiles || payload.entries.some((entry) => !entry.isDir);
  const hasFolders = payload.hasFolders || payload.entries.some((entry) => entry.isDir);
  if (count <= 1) {
    return hasFolders && !hasFiles ? 'folder' : 'file';
  }
  if (hasFiles && hasFolders) return 'mixed';
  return hasFolders ? 'folders' : 'files';
}

function resolveSingleFileIcon(payload: FilesPreviewPayload): FilesPreviewIcon | null {
  if (payload.stackIcons && payload.stackIcons.length > 0) {
    return payload.stackIcons[0];
  }
  const entry = payload.entries[0];
  if (!entry) return null;
  return {
    isDir: entry.isDir,
    exists: entry.exists,
    iconDataUrl: entry.iconDataUrl,
  };
}

function getLru<V>(map: Map<string, V>, key: string): V | undefined {
  const value = map.get(key);
  if (value === undefined) return undefined;
  map.delete(key);
  map.set(key, value);
  return value;
}

function putBounded<V>(map: Map<string, V>, key: string, value: V, limit: number) {
  map.delete(key);
  map.set(key, value);
  while (map.size > limit) {
    const oldest = map.keys().next().value;
    if (oldest === undefined) break;
    map.delete(oldest);
  }
}

function getFilesPreviewLru(key: string, now = Date.now()): FilesPreviewPayload | undefined {
  const entry = filesPreviewCache.get(key);
  if (entry === undefined) return undefined;
  filesPreviewCache.delete(key);
  if (entry.expiresAt <= now) return undefined;
  filesPreviewCache.set(key, entry);
  return entry.payload;
}

function putFilesPreviewBounded(key: string, payload: FilesPreviewPayload, now = Date.now()) {
  pruneExpiredMediaCaches(now);
  putBounded(
    filesPreviewCache,
    key,
    { payload, expiresAt: now + FILES_PREVIEW_CACHE_TTL_MS },
    MAX_FILES_PREVIEW_CACHE,
  );
}

export function pruneExpiredMediaCaches(now = Date.now()): number {
  let removed = 0;
  for (const [key, entry] of filesPreviewCache) {
    if (entry.expiresAt <= now) {
      filesPreviewCache.delete(key);
      removed += 1;
    }
  }
  return removed;
}

export function clearMediaSessionCache() {
  filesPreviewCache.clear();
  warmImageUrls.clear();
  lastListScrollAt = 0;
  fastScrollUntil = 0;
  releaseImagePaletteCanvas();
}

export function hibernateMediaCaches() {
  clearMediaSessionCache();
}

export function mediaImageUrl(
  recordId: string,
  maxPixels: number,
  maxHeight?: number,
  version?: string | number | null,
  detailScope = false,
  iconCover = false,
) {
  const base = typeof window !== 'undefined'
    && window.location.protocol === 'http:'
    && window.location.hostname.endsWith('.localhost')
    ? 'http://nami-media.localhost'
    : 'nami-media://localhost';
  const height = maxHeight ? `&h=${maxHeight}` : '';
  const rev = version !== undefined && version !== null && /^\d+$/.test(String(version)) ? `&v=${version}` : '';
  const scope = detailScope ? '&scope=detail' : '';
  const cover = iconCover ? '&fit=cover&trim=1' : '';
  return `${base}/image/${encodeURIComponent(recordId)}?w=${maxPixels}${height}${rev}${scope}${cover}`;
}

let sharedMediaObserver: IntersectionObserver | null = null;
let sharedMediaObserverCtor: typeof IntersectionObserver | null = null;
const sharedMediaVisibilityListeners = new Map<Element, (intersecting: boolean) => void>();

function ensureSharedMediaObserver(): IntersectionObserver | null {
  if (typeof IntersectionObserver === 'undefined') return null;
  if (sharedMediaObserver && sharedMediaObserverCtor !== IntersectionObserver) {
    sharedMediaObserver.disconnect();
    sharedMediaObserver = null;
    sharedMediaVisibilityListeners.clear();
  }
  if (!sharedMediaObserver) {
    sharedMediaObserverCtor = IntersectionObserver;
    sharedMediaObserver = new IntersectionObserver((entries) => {
      let broadcastIntersecting: boolean | null = null;
      for (const entry of entries) {
        if (entry.target) {
          sharedMediaVisibilityListeners.get(entry.target)?.(entry.isIntersecting);
        } else {
          broadcastIntersecting = Boolean(broadcastIntersecting || entry.isIntersecting);
        }
      }
      if (broadcastIntersecting !== null) {
        for (const listener of [...sharedMediaVisibilityListeners.values()]) {
          listener(broadcastIntersecting);
        }
      }
    });
  }
  return sharedMediaObserver;
}

function observeMediaVisibility(node: Element, onChange: (intersecting: boolean) => void, once = false): () => void {
  const observer = ensureSharedMediaObserver();
  if (!observer) {
    onChange(true);
    return () => {};
  }
  let active = true;
  const dispose = () => {
    if (!active) return;
    active = false;
    sharedMediaVisibilityListeners.delete(node);
    sharedMediaObserver?.unobserve?.(node);
    if (sharedMediaVisibilityListeners.size === 0 && sharedMediaObserver) {
      sharedMediaObserver.disconnect();
      sharedMediaObserver = null;
    }
  };
  sharedMediaVisibilityListeners.set(node, (intersecting) => {
    if (!active) return;
    if (once) {
      if (!intersecting) return;
      dispose();
      onChange(true);
      return;
    }
    onChange(intersecting);
  });
  observer.observe(node);
  return dispose;
}

function useVisible(enabled: boolean, trackVisibility = false) {
  const element = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    if (!enabled) {
      setVisible(false);
      return;
    }
    if (typeof IntersectionObserver === 'undefined') { setVisible(true); return; }
    const node = element.current;
    if (!node) return;
    return observeMediaVisibility(node, setVisible, !trackVisibility);
  }, [enabled, trackVisibility]);
  return { element, visible };
}

const viewportResizeListeners = new Set<() => void>();
let viewportResizeTimer: number | null = null;

function handleSharedViewportResize() {
  if (viewportResizeTimer !== null) window.clearTimeout(viewportResizeTimer);
  viewportResizeTimer = window.setTimeout(() => {
    viewportResizeTimer = null;
    for (const listener of [...viewportResizeListeners]) listener();
  }, 120);
}

function subscribeViewportResize(listener: () => void): () => void {
  viewportResizeListeners.add(listener);
  if (viewportResizeListeners.size === 1) {
    window.addEventListener('resize', handleSharedViewportResize);
  }
  return () => {
    viewportResizeListeners.delete(listener);
    if (viewportResizeListeners.size === 0) {
      window.removeEventListener('resize', handleSharedViewportResize);
      if (viewportResizeTimer !== null) {
        window.clearTimeout(viewportResizeTimer);
        viewportResizeTimer = null;
      }
    }
  };
}

function previewPixelLimit(overviewStage = false, containerWidth = 0, detailScope = false) {
  const scale = Math.max(1, window.devicePixelRatio || 1);
  const cap = overviewStage || detailScope ? 1536 : 2048;
  const logicalWidth = containerWidth > 0 ? containerWidth : window.innerWidth;
  const step = detailScope ? 128 : 256;
  return Math.min(cap, Math.max(320, Math.ceil(logicalWidth * scale / step) * step));
}

function previewHeightLimit(maxDisplayHeight?: number) {
  if (!maxDisplayHeight) return undefined;
  const scale = Math.max(1, window.devicePixelRatio || 1);
  return Math.min(2048, Math.max(32, Math.ceil(maxDisplayHeight * scale)));
}

export const MIN_VECTOR_DETAIL_EDGE = 128;

export function isSvgFilePath(path: string): boolean {
  return /\.svg$/i.test(path);
}

export function resolveDetailDisplayDimensions(
  intrinsicWidth: number | null | undefined,
  intrinsicHeight: number | null | undefined,
  vector: boolean,
): { width: number; height: number } | null {
  if (
    typeof intrinsicWidth !== 'number' || intrinsicWidth <= 0
    || typeof intrinsicHeight !== 'number' || intrinsicHeight <= 0
  ) {
    return null;
  }
  if (!vector) {
    return { width: intrinsicWidth, height: intrinsicHeight };
  }
  const longest = Math.max(intrinsicWidth, intrinsicHeight);
  if (longest >= MIN_VECTOR_DETAIL_EDGE) {
    return { width: intrinsicWidth, height: intrinsicHeight };
  }
  const scale = MIN_VECTOR_DETAIL_EDGE / longest;
  return {
    width: Math.max(1, Math.round(intrinsicWidth * scale)),
    height: Math.max(1, Math.round(intrinsicHeight * scale)),
  };
}

export const ImagePreview = memo(function ImagePreview({ recordId, native, active = true, maxDisplayHeight, overviewStage = false, detailScope = false, loadDelayMs = 0, intrinsicWidth, intrinsicHeight, vector = false, cacheBust, hibernateMs = IMAGE_HIBERNATE_MS, fallback, onImageLoad, onImageError, onEnlarge, enlargeLabel, t = fallbackTranslate }: {
  recordId: string;
  native: boolean;
  active?: boolean;
  maxDisplayHeight?: number;
  overviewStage?: boolean;
  detailScope?: boolean;
  loadDelayMs?: number;
  intrinsicWidth?: number | null;
  intrinsicHeight?: number | null;
  vector?: boolean;
  cacheBust?: string | number | null;
  hibernateMs?: number;
  fallback?: ReactNode;
  onImageLoad?: (img: HTMLImageElement) => void;
  onImageError?: () => void;
  onEnlarge?: () => Promise<boolean> | void;
  enlargeLabel?: string;
  t?: Translate;
}) {
  const [mediaActive, setMediaActive] = useState(active);
  useEffect(() => {
    if (active) {
      setMediaActive(true);
      return;
    }
    if (!mediaActive) return;
    const timer = window.setTimeout(() => setMediaActive(false), hibernateMs);
    return () => window.clearTimeout(timer);
  }, [active, mediaActive, hibernateMs]);

  const { element, visible } = useVisible(native && mediaActive, true);
  const [resizeTick, setResizeTick] = useState(0);
  const maxHeight = previewHeightLimit(maxDisplayHeight);
  const versionKey = cacheBust !== undefined && cacheBust !== null ? String(cacheBust) : '';
  const scopeKey = detailScope ? ':d' : '';
  const cacheKey = versionKey ? `${recordId}:${maxHeight ?? 0}${scopeKey}:${versionKey}` : `${recordId}:${maxHeight ?? 0}${scopeKey}`;
  const warmUrl = native && mediaActive ? getLru(warmImageUrls, cacheKey) ?? null : null;
  const [imageState, setImageState] = useState<{ key: string; src: string; loaded: boolean } | null>(() => (
    warmUrl ? { key: cacheKey, src: warmUrl, loaded: true } : null
  ));
  const [failedKey, setFailedKey] = useState<string | null>(null);
  let activeState: { key: string; src: string; loaded: boolean } | null = null;
  if (native && mediaActive) {
    if (imageState?.key === cacheKey) activeState = imageState;
    else if (warmUrl && failedKey !== cacheKey) activeState = { key: cacheKey, src: warmUrl, loaded: true };
  }
  const src = activeState?.src ?? null;
  const loaded = activeState?.loaded ?? false;
  const failed = native && mediaActive && failedKey === cacheKey;
  const imgRef = useRef<HTMLImageElement>(null);
  const activeStateRef = useRef(activeState);
  activeStateRef.current = activeState;
  const cacheKeyRef = useRef(cacheKey);
  cacheKeyRef.current = cacheKey;
  const onImageLoadRef = useRef(onImageLoad);
  onImageLoadRef.current = onImageLoad;
  const onImageErrorRef = useRef(onImageError);
  onImageErrorRef.current = onImageError;
  const prevCacheKeyRef = useRef(cacheKey);
  const reportedLoadRef = useRef<string | null>(null);

  function markLoaded(img: HTMLImageElement, readyKey: string, readySrc: string) {
    if (cacheKeyRef.current !== readyKey || activeStateRef.current?.src !== readySrc) return;
    if (!activeStateRef.current.loaded) {
      const nextState = { key: readyKey, src: readySrc, loaded: true };
      activeStateRef.current = nextState;
      setImageState(nextState);
    }
    putBounded(warmImageUrls, readyKey, readySrc, MAX_WARM_IMAGE_URLS);
    const reportKey = `${readyKey}:${readySrc}`;
    if (reportedLoadRef.current !== reportKey) {
      reportedLoadRef.current = reportKey;
      onImageLoadRef.current?.(img);
    }
  }

  useEffect(() => {
    setFailedKey((current) => (current === cacheKey ? current : null));
  }, [cacheKey]);

  useEffect(() => {
    if (!mediaActive) {
      releaseImgElement(imgRef.current);
      warmImageUrls.delete(cacheKey);
      reportedLoadRef.current = null;
      activeStateRef.current = null;
      setImageState(null);
      setFailedKey(null);
    }
  }, [mediaActive, cacheKey]);

  useEffect(() => () => {
    releaseImgElement(imgRef.current);
  }, []);

  useEffect(() => {
    if (!visible || !mediaActive) return;
    return subscribeViewportResize(() => setResizeTick((tick) => tick + 1));
  }, [visible, mediaActive]);

  useEffect(() => {
    if (!native || !mediaActive || !visible) return;
    const containerWidth = element.current?.clientWidth ?? 0;
    const measuredPixels = previewPixelLimit(overviewStage, containerWidth, detailScope);
    const next = mediaImageUrl(recordId, measuredPixels, maxHeight, cacheBust, detailScope);
    const commit = () => {
      setFailedKey((current) => (current === cacheKey ? null : current));
      const current = activeStateRef.current;
      if (current?.key === cacheKey && current.src === next) return;
      const nextLoaded = (current?.key === cacheKey && current.loaded) || getLru(warmImageUrls, cacheKey) === next;
      const nextState = { key: cacheKey, src: next, loaded: nextLoaded };
      activeStateRef.current = nextState;
      setImageState(nextState);
    };
    const isWarm = getLru(warmImageUrls, cacheKey) === next
      || (activeStateRef.current?.key === cacheKey && activeStateRef.current.src === next);
    const effectiveDelay = !detailScope && loadDelayMs <= 0 && !isWarm && isFastScrolling()
      ? FAST_SCROLL_IMAGE_DEFER_MS
      : loadDelayMs;
    if (isWarm || effectiveDelay <= 0) {
      commit();
      return;
    }
    const timer = window.setTimeout(commit, effectiveDelay);
    return () => window.clearTimeout(timer);
  }, [native, mediaActive, visible, recordId, cacheKey, maxHeight, overviewStage, cacheBust, detailScope, loadDelayMs, resizeTick, element]);

  useLayoutEffect(() => {
    if (prevCacheKeyRef.current !== cacheKey) {
      prevCacheKeyRef.current = cacheKey;
      reportedLoadRef.current = null;
    }
    const img = imgRef.current;
    if (!src || !img || img.getAttribute('src') !== src || !img.complete || img.naturalWidth <= 0) return;
    markLoaded(img, cacheKey, src);
  }, [src, cacheKey]);

  const displayDimensions = !maxDisplayHeight || overviewStage
    ? resolveDetailDisplayDimensions(intrinsicWidth, intrinsicHeight, vector)
    : null;
  const overviewSmallVector = overviewStage
    && vector
    && displayDimensions !== null
    && typeof intrinsicWidth === 'number'
    && typeof intrinsicHeight === 'number'
    && Math.max(intrinsicWidth, intrinsicHeight) < MIN_VECTOR_DETAIL_EDGE;
  const boxDimensions = !overviewStage || overviewSmallVector ? displayDimensions : null;
  const boxStyle: CSSProperties | undefined = boxDimensions
    ? { width: `min(100%, ${boxDimensions.width}px)`, aspectRatio: `${intrinsicWidth} / ${intrinsicHeight}` }
    : undefined;
  const placeholderHasIntrinsic = !overviewStage && boxDimensions !== null;
  const placeholderStyle = placeholderHasIntrinsic ? boxStyle : undefined;
  const imagePending = Boolean(src && !loaded);
  const listImageLoading = !detailScope && !overviewStage && Boolean(maxDisplayHeight) && !loaded && !failed;

  const image = src
    ? <PreviewImage
      imgRef={imgRef}
      detailScope={detailScope}
      visible={active && visible}
      src={src}
      width={boxDimensions?.width}
      height={boxDimensions?.height}
      data-intrinsic={boxDimensions && !onEnlarge ? 'true' : undefined}
      data-vector={vector ? 'true' : undefined}
      data-loading={imagePending && !onEnlarge ? 'true' : undefined}
      style={!onEnlarge ? boxStyle : undefined}
      crossOrigin={onImageLoad ? 'anonymous' : undefined}
      decoding="async"
      draggable={false}
      alt={t('clipboardImage')}
      onLoad={(event) => markLoaded(event.currentTarget, cacheKey, src)}
      onError={() => {
        if (cacheKeyRef.current !== cacheKey || activeStateRef.current?.src !== src) return;
        warmImageUrls.delete(cacheKey);
        reportedLoadRef.current = null;
        activeStateRef.current = null;
        setImageState(null);
        setFailedKey(cacheKey);
        onImageErrorRef.current?.();
      }}
    />
    : null;

  const fallbackNode = fallback !== undefined
    ? fallback
    : <span className="clipboard-media-placeholder" role="img" aria-label={t('imageUnavailableAria')}><span className="clipboard-row-icon"><Image className="clipboard-row-icon-svg" /></span></span>;

  return <span ref={element} className="clipboard-image-preview" data-overview-stage={overviewStage ? 'true' : undefined} data-list-loading={listImageLoading ? 'true' : undefined} data-tauri-drag-region={onEnlarge ? 'false' : undefined}>{image ? (onEnlarge ? <button type="button" className="clipboard-image-trigger" data-intrinsic={boxDimensions ? 'true' : undefined} data-vector={vector ? 'true' : undefined} data-loading={imagePending ? 'true' : undefined} style={boxStyle} data-tauri-drag-region="false" aria-label={enlargeLabel} onClick={() => { void onEnlarge(); }}>{image}{imagePending && <ActivityBeam label={t('working')} />}</button> : image) : failed ? fallbackNode : <span className="clipboard-media-placeholder" data-intrinsic={placeholderHasIntrinsic ? 'true' : undefined} style={placeholderStyle}>{mediaActive && visible && loadDelayMs <= 0 ? <ActivityBeam label={t('working')} /> : null}</span>}</span>;
});

export function FileIcon({ entry }: { entry: FileEntry }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => { setFailed(false); }, [entry.iconDataUrl]);
  return entry.iconDataUrl && !failed ? <img src={entry.iconDataUrl} decoding="async" alt="" onError={() => setFailed(true)} /> : entry.isDir ? <Folder aria-hidden="true" /> : <File aria-hidden="true" />;
}

function ImageFallbackBadge() {
  return <span className="clipboard-row-icon" data-file-icon="image-fallback" data-icon-kind="image" aria-hidden="true">
    <Image className="clipboard-row-icon-svg" />
  </span>;
}

function MultiFileCountBadge({ kind, count }: { kind: FilesIconKind; count: number }) {
  const label = count > 99 ? '99+' : String(count);
  return <span className="clipboard-row-icon clipboard-file-count-slot" data-file-icon={kind} data-file-count={count} aria-hidden="true">
    <span className="clipboard-file-count-badge" data-compact={label.length >= 3 || undefined}>{label}</span>
  </span>;
}

function SingleFileRowIcon({ icon, isDir }: { icon: FilesPreviewIcon | null; isDir: boolean }) {
  const [failed, setFailed] = useState(false);
  const url = icon?.iconDataUrl ?? null;
  useEffect(() => { setFailed(false); }, [url]);
  if (url && !failed) {
    return <span className="clipboard-row-icon clipboard-file-icon-single" data-file-icon={isDir ? 'folder' : 'file'} aria-hidden="true">
      <img
        className="clipboard-file-icon-img"
        data-is-dir={isDir}
        src={url}
        decoding="async"
        draggable={false}
        alt=""
        onError={() => setFailed(true)}
      />
    </span>;
  }
  return <span className="clipboard-row-icon" data-file-icon={isDir ? 'folder' : 'file'} aria-hidden="true">
    {isDir ? <Folder className="clipboard-row-icon-svg" /> : <File className="clipboard-row-icon-svg" />}
  </span>;
}

export function FileRowIcon({ payload, imageFilePreviewEnabled = true }: { payload: FilesPreviewPayload; imageFilePreviewEnabled?: boolean }) {
  const resolvedTotal = Math.max(payload.totalCount, payload.entries.length);
  const kind = resolveFilesIconKind(payload);
  if (resolvedTotal >= 2) {
    return <MultiFileCountBadge kind={kind} count={resolvedTotal} />;
  }
  const single = payload.entries[0];
  if (imageFilePreviewEnabled && single && single.exists && !single.isDir && single.isImage && single.previewable === false) {
    return <ImageFallbackBadge />;
  }
  const icon = resolveSingleFileIcon(payload);
  return <SingleFileRowIcon icon={icon} isDir={single ? single.isDir : kind === 'folder'} />;
}

function renderSingleFileName(name: string): ReactNode {
  const clean = stripUnsafeTitleScalars(name);
  const parts = splitMiddleTruncate(clean);
  if (!parts) return clean;
  return (
    <span className="clipboard-row-middle-truncate">
      <span className="clipboard-row-truncate-start">{parts[0]}</span>
      <span className="clipboard-row-truncate-end">{parts[1]}</span>
    </span>
  );
}

export function isFileEntryMissing(entry: FileEntry): boolean {
  return !entry.exists && !entry.accessDenied;
}

export function isAllMissingFiles(entries: FileEntry[], totalCount: number): boolean {
  const resolvedTotal = Math.max(totalCount, entries.length);
  return resolvedTotal === entries.length && entries.every(isFileEntryMissing);
}

export function isAllAccessDeniedFiles(entries: FileEntry[], totalCount: number): boolean {
  const resolvedTotal = Math.max(totalCount, entries.length);
  return entries.length > 0 && resolvedTotal === entries.length && entries.every((entry) => Boolean(entry.accessDenied));
}

export function FileList({ entries, totalCount, hasFiles, hasFolders, stackIcons, hideIcon = false, imageFilePreviewEnabled = true }: {
  entries: FileEntry[];
  totalCount?: number;
  hasFiles?: boolean;
  hasFolders?: boolean;
  stackIcons?: FilesPreviewIcon[];
  hideIcon?: boolean;
  imageFilePreviewEnabled?: boolean;
}) {
  if (entries.length === 0) return <span className="clipboard-files" />;
  const resolvedTotal = Math.max(totalCount ?? entries.length, entries.length);
  const payload: FilesPreviewPayload = {
    entries,
    totalCount: resolvedTotal,
    hasFiles: hasFiles ?? entries.some((entry) => !entry.isDir),
    hasFolders: hasFolders ?? entries.some((entry) => entry.isDir),
    stackIcons,
  };
  const kind = resolveFilesIconKind(payload);
  const allMissing = isAllMissingFiles(entries, resolvedTotal);
  const allAccessDenied = isAllAccessDeniedFiles(entries, resolvedTotal);
  const single = resolvedTotal === 1 ? entries[0] : null;
  const hasMore = resolvedTotal > entries.length;
  return <span className="clipboard-files" data-file-kind={kind}>
    <span className="clipboard-file" data-missing={allMissing} data-access-denied={allAccessDenied || undefined}>
      {!hideIcon && <FileRowIcon payload={payload} imageFilePreviewEnabled={imageFilePreviewEnabled} />}
      <span className="clipboard-file-name">
        {single
          ? <span className="clipboard-file-name-item" data-missing={isFileEntryMissing(single) || undefined} data-access-denied={single.accessDenied || undefined}>{renderSingleFileName(single.name)}</span>
          : <>
            {entries.map((entry, index) => <Fragment key={`${index}:${entry.path}`}>
              {index > 0 && ', '}
              <span className="clipboard-file-name-item" data-missing={isFileEntryMissing(entry) || undefined} data-access-denied={entry.accessDenied || undefined}>{entry.name}</span>
            </Fragment>)}
            {hasMore && ', …'}
          </>}
      </span>
    </span>
  </span>;
}

type MediaProps = {
  record: ClipboardRecord;
  native: boolean;
  active: boolean;
  maxDisplayHeight?: number;
  imageFilePreviewEnabled?: boolean;
  t?: Translate;
};

export function isSingleImage(entries: FileEntry[]) {
  return entries.length === 1 && entries[0].exists && !entries[0].isDir && entries[0].isImage && entries[0].previewable !== false;
}

function resolveSinglePreviewableImage(preview: FilesPreviewPayload | null, imageFilePreviewEnabled: boolean): FileEntry | null {
  if (!imageFilePreviewEnabled || !preview || preview.totalCount !== 1 || !isSingleImage(preview.entries)) return null;
  return preview.entries[0];
}

function SingleImageFileThumb({
  recordId,
  version,
  vector = false,
  native,
  active,
  visible,
  externalFailed = false,
  onError,
}: {
  recordId: string;
  version?: number;
  vector?: boolean;
  native: boolean;
  active: boolean;
  visible: boolean;
  externalFailed?: boolean;
  onError?: () => void;
}) {
  const [mediaActive, setMediaActive] = useState(active);
  const mediaActiveRef = useRef(mediaActive);
  mediaActiveRef.current = mediaActive;
  useEffect(() => {
    if (active) {
      setMediaActive(true);
      return;
    }
    if (!mediaActive) return;
    const timer = window.setTimeout(() => setMediaActive(false), IMAGE_HIBERNATE_MS);
    return () => window.clearTimeout(timer);
  }, [active, mediaActive]);

  const cacheKey = version !== undefined ? `${recordId}:file-thumb-sq44:${version}` : `${recordId}:file-thumb-sq44`;
  const [src, setSrc] = useState<string | null>(() => (native && active ? getLru(warmImageUrls, cacheKey) ?? null : null));
  const [localFailed, setLocalFailed] = useState(false);
  const failed = localFailed || externalFailed;
  const thumb = useVisible(native && mediaActive && visible && !failed, true);
  const thumbImgRef = useRef<HTMLImageElement>(null);

  useEffect(() => () => {
    releaseImgElement(thumbImgRef.current);
  }, []);

  useEffect(() => {
    setSrc(native && mediaActiveRef.current ? getLru(warmImageUrls, cacheKey) ?? null : null);
    setLocalFailed(false);
  }, [recordId, cacheKey, native]);

  useEffect(() => {
    if (!mediaActive) {
      releaseImgElement(thumbImgRef.current);
      warmImageUrls.delete(cacheKey);
      setSrc(null);
      setLocalFailed(false);
    }
  }, [mediaActive, cacheKey]);

  useEffect(() => {
    if (!native || !mediaActive || !visible) return;
    const next = mediaImageUrl(recordId, 44, 44, version, false, true);
    const commit = () => {
      setLocalFailed(false);
      setSrc((current) => (current === next ? current : next));
    };
    if (getLru(warmImageUrls, cacheKey) === next || !isFastScrolling()) {
      commit();
      return;
    }
    const timer = window.setTimeout(commit, FAST_SCROLL_IMAGE_DEFER_MS);
    return () => window.clearTimeout(timer);
  }, [native, mediaActive, visible, recordId, version, cacheKey]);

  if (!native || failed) return <ImageFallbackBadge />;
  if (!src) return <span ref={thumb.element} className="clipboard-row-icon clipboard-file-thumb-pending" aria-hidden="true" />;
  return <span ref={thumb.element} className="clipboard-file-thumb" data-vector={vector ? 'true' : undefined} aria-hidden="true">
    <ListImage
      visible={active && visible && thumb.visible}
      imgRef={thumbImgRef}
      src={src}
      alt=""
      decoding="async"
      draggable={false}
      onLoad={() => { putBounded(warmImageUrls, cacheKey, src, MAX_WARM_IMAGE_URLS); }}
      onError={() => {
        warmImageUrls.delete(cacheKey);
        setSrc(null);
        setLocalFailed(true);
        onError?.();
      }}
    />
  </span>;
}

function SingleImageFileRow({
  recordId,
  entry,
  native,
  active,
  visible,
  thumbFailed = false,
  onThumbError,
  hideIcon = false,
}: {
  recordId: string;
  entry: FileEntry;
  native: boolean;
  active: boolean;
  visible: boolean;
  thumbFailed?: boolean;
  onThumbError?: () => void;
  hideIcon?: boolean;
}) {
  return <span className="clipboard-files" data-file-kind="image-file">
    <span className="clipboard-file" data-missing={isFileEntryMissing(entry)} data-access-denied={entry.accessDenied || undefined}>
      {!hideIcon && <SingleImageFileThumb
        recordId={recordId}
        version={entry.mtimeMs}
        vector={isSvgFilePath(entry.path)}
        native={native}
        active={active}
        visible={visible}
        externalFailed={thumbFailed}
        onError={onThumbError}
      />}
      <span className="clipboard-file-name">
        <span className="clipboard-file-name-item" data-missing={isFileEntryMissing(entry) || undefined} data-access-denied={entry.accessDenied || undefined}>
          {renderSingleFileName(entry.name)}
        </span>
      </span>
    </span>
  </span>;
}

export function useFilesPreview(record: ClipboardRecord, native: boolean, active: boolean, enabled = true, imageFilePreviewEnabled = true) {
  const { element, visible } = useVisible(enabled && native && active);
  const cacheKey = `${record.id}:${record.text}:${imageFilePreviewEnabled ? '1' : '0'}`;
  const [preview, setPreview] = useState<FilesPreviewPayload | null>(() => (enabled && native ? getFilesPreviewLru(cacheKey) ?? null : null));
  const [failed, setFailed] = useState(false);
  const [thumbFailedKey, setThumbFailedKey] = useState<string | null>(null);
  const [refreshTick, setRefreshTick] = useState(0);
  const staleAfterInactive = useRef(false);
  useEffect(() => {
    if (!enabled || !native || !active) return;
    let listeners = filesPreviewInvalidationListeners.get(record.id);
    if (!listeners) {
      listeners = new Set();
      filesPreviewInvalidationListeners.set(record.id, listeners);
    }
    const trigger = () => setRefreshTick((value) => value + 1);
    listeners.add(trigger);
    return () => {
      listeners.delete(trigger);
      if (listeners.size === 0) filesPreviewInvalidationListeners.delete(record.id);
    };
  }, [enabled, native, active, record.id]);
  const singleImageEntry = resolveSinglePreviewableImage(preview, imageFilePreviewEnabled);
  const singleThumbKey = singleImageEntry
    ? `${record.id}:${singleImageEntry.path}:${singleImageEntry.mtimeMs ?? ''}`
    : null;
  const thumbFailed = Boolean(singleThumbKey && thumbFailedKey === singleThumbKey);
  const markThumbFailed = useCallback(() => {
    if (singleThumbKey) setThumbFailedKey(singleThumbKey);
  }, [singleThumbKey]);

  useEffect(() => {
    if (!enabled) {
      setPreview(null);
      setFailed(false);
      setThumbFailedKey(null);
      return;
    }
    if (!active) {
      staleAfterInactive.current = true;
      setFailed(false);
      // Keep mounted entries warm across brief inactivity so the 20s hibernation window works;
      // reclaim file metadata once hibernated.
      const timer = window.setTimeout(() => {
        filesPreviewCache.delete(cacheKey);
        setPreview(null);
        setThumbFailedKey(null);
      }, IMAGE_HIBERNATE_MS);
      return () => window.clearTimeout(timer);
    }
    const needsRevalidate = staleAfterInactive.current;
    const cached = native ? getFilesPreviewLru(cacheKey) : undefined;
    if (cached && !needsRevalidate) {
      setPreview(cached);
      setFailed(false);
      return;
    }
    if (cached) {
      setPreview(cached);
      setFailed(false);
    }
    if (!native || !visible) return;
    let disposed = false;
    setFailed(false);
    void invoke<FilesPreviewResponse>('clipboard_files', { recordId: record.id }).then((response) => {
      if (disposed) return;
      const next = normalizeFilesPreview(response);
      staleAfterInactive.current = false;
      putFilesPreviewBounded(cacheKey, next);
      setPreview(next);
      setThumbFailedKey(null);
    }).catch(() => {
      if (disposed) return;
      if (!cached) setFailed(true);
    });
    return () => { disposed = true; };
  }, [enabled, native, visible, active, record.id, cacheKey, refreshTick]);

  return { element, visible, preview, failed, thumbFailed, markThumbFailed };
}

export function FilesPreviewIconSlot({
  recordId,
  preview,
  native,
  active,
  visible,
  thumbFailed = false,
  onThumbError,
  imageFilePreviewEnabled = true,
  fallback,
}: {
  recordId: string;
  preview: FilesPreviewPayload | null;
  native: boolean;
  active: boolean;
  visible: boolean;
  thumbFailed?: boolean;
  onThumbError?: () => void;
  imageFilePreviewEnabled?: boolean;
  fallback: ReactNode;
}) {
  if (!preview || preview.entries.length === 0) return <>{fallback}</>;
  const singleImageEntry = resolveSinglePreviewableImage(preview, imageFilePreviewEnabled);
  if (singleImageEntry) {
    return <SingleImageFileThumb
      recordId={recordId}
      version={singleImageEntry.mtimeMs}
      vector={isSvgFilePath(singleImageEntry.path)}
      native={native}
      active={active}
      visible={visible}
      externalFailed={thumbFailed}
      onError={onThumbError}
    />;
  }
  return <FileRowIcon payload={preview} imageFilePreviewEnabled={imageFilePreviewEnabled} />;
}

export const FilesPreviewContent = memo(function FilesPreviewContent({
  recordId,
  preview,
  failed,
  native,
  active,
  visible,
  thumbFailed = false,
  onThumbError,
  hideIcon = false,
  imageFilePreviewEnabled = true,
  t = fallbackTranslate,
}: {
  recordId: string;
  preview: FilesPreviewPayload | null;
  failed: boolean;
  native: boolean;
  active: boolean;
  visible: boolean;
  thumbFailed?: boolean;
  onThumbError?: () => void;
  hideIcon?: boolean;
  imageFilePreviewEnabled?: boolean;
  t?: Translate;
}) {
  if (failed) {
    return <span className="clipboard-media-placeholder" role="img" aria-label={t('filesUnavailableAria')}><span className="clipboard-row-icon"><File className="clipboard-row-icon-svg" /></span></span>;
  }
  if (!preview) {
    return <span className="clipboard-media-placeholder">{active && visible ? <ActivityBeam label={t('working')} /> : null}</span>;
  }
  const singleImageEntry = resolveSinglePreviewableImage(preview, imageFilePreviewEnabled);
  return singleImageEntry
    ? <SingleImageFileRow
      recordId={recordId}
      entry={singleImageEntry}
      native={native}
      active={active}
      visible={visible}
      thumbFailed={thumbFailed}
      onThumbError={onThumbError}
      hideIcon={hideIcon}
    />
    : <FileList entries={preview.entries} totalCount={preview.totalCount} hasFiles={preview.hasFiles} hasFolders={preview.hasFolders} stackIcons={preview.stackIcons} hideIcon={hideIcon} imageFilePreviewEnabled={imageFilePreviewEnabled} />;
});

const FilesPreview = memo(function FilesPreview({ record, native, active, imageFilePreviewEnabled = true, t = fallbackTranslate }: MediaProps) {
  const { element, visible, preview, failed, thumbFailed, markThumbFailed } = useFilesPreview(record, native, active, true, imageFilePreviewEnabled);
  return <span ref={element} className="clipboard-media">
    <FilesPreviewContent
      recordId={record.id}
      preview={preview}
      failed={failed}
      native={native}
      active={active}
      visible={visible}
      thumbFailed={thumbFailed}
      onThumbError={markThumbFailed}
      imageFilePreviewEnabled={imageFilePreviewEnabled}
      t={t}
    />
  </span>;
});

export const ClipboardMedia = memo(function ClipboardMedia({ record, native, active, maxDisplayHeight = DEFAULT_CLIPBOARD_IMAGE_HEIGHT, imageFilePreviewEnabled = true, t }: MediaProps) {
  return record.kind === 'image'
    ? <ImagePreview recordId={record.id} native={native} active={active} maxDisplayHeight={maxDisplayHeight} t={t} />
    : <FilesPreview record={record} native={native} active={active} maxDisplayHeight={maxDisplayHeight} imageFilePreviewEnabled={imageFilePreviewEnabled} t={t} />;
});
