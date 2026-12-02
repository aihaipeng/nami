import { Fragment, useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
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
export const IMAGE_HIBERNATE_MS = 20_000;

const MAX_SESSION_MEDIA_CACHE = 256;
const filesPreviewCache = new Map<string, FilesPreviewPayload>();
const warmImageUrls = new Map<string, string>();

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

function resolveStackIcons(payload: FilesPreviewPayload): FilesPreviewIcon[] {
  if (payload.stackIcons && payload.stackIcons.length > 0) {
    return payload.stackIcons.slice(0, 3);
  }
  const { entries } = payload;
  if (entries.length === 0) return [];
  const toIcon = (entry: FileEntry): FilesPreviewIcon => ({
    isDir: entry.isDir,
    exists: entry.exists,
    iconDataUrl: entry.iconDataUrl,
  });
  const total = Math.max(payload.totalCount, entries.length);
  if (total === 1) return [toIcon(entries[0])];
  if (total === 2 && entries.length >= 2) return [toIcon(entries[0]), toIcon(entries[1])];

  const first = entries[0];
  const hasFiles = payload.hasFiles || entries.some((entry) => !entry.isDir);
  const hasFolders = payload.hasFolders || entries.some((entry) => entry.isDir);
  const icons: FilesPreviewIcon[] = [toIcon(first)];
  if (hasFiles && hasFolders) {
    const oppIndex = entries.findIndex((entry, index) => index > 0 && entry.isDir !== first.isDir);
    if (oppIndex > 0) {
      icons.push(toIcon(entries[oppIndex]));
      const thirdIndex = oppIndex === 1 ? 2 : 1;
      if (entries[thirdIndex]) icons.push(toIcon(entries[thirdIndex]));
    } else {
      icons.push({ isDir: !first.isDir, exists: true, iconDataUrl: null });
      if (entries[1]) icons.push(toIcon(entries[1]));
    }
  } else {
    if (entries[1]) icons.push(toIcon(entries[1]));
    if (entries[2]) icons.push(toIcon(entries[2]));
  }
  return icons.slice(0, 3);
}

function putBounded<V>(map: Map<string, V>, key: string, value: V) {
  map.delete(key);
  map.set(key, value);
  if (map.size > MAX_SESSION_MEDIA_CACHE) {
    const oldest = map.keys().next().value;
    if (oldest !== undefined) map.delete(oldest);
  }
}

export function clearMediaSessionCache() {
  filesPreviewCache.clear();
  warmImageUrls.clear();
  releaseImagePaletteCanvas();
}

export function mediaImageUrl(
  recordId: string,
  maxPixels: number,
  maxHeight?: number,
  version?: string | number | null,
  detailScope = false,
) {
  const base = typeof window !== 'undefined'
    && window.location.protocol === 'http:'
    && window.location.hostname.endsWith('.localhost')
    ? 'http://nami-media.localhost'
    : 'nami-media://localhost';
  const height = maxHeight ? `&h=${maxHeight}` : '';
  const rev = version !== undefined && version !== null && /^\d+$/.test(String(version)) ? `&v=${version}` : '';
  const scope = detailScope ? '&scope=detail' : '';
  return `${base}/image/${encodeURIComponent(recordId)}?w=${maxPixels}${height}${rev}${scope}`;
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

function previewPixelLimit(overviewStage = false) {
  const scale = Math.max(1, window.devicePixelRatio || 1);
  const cap = overviewStage ? 1536 : 2048;
  return Math.min(cap, Math.max(320, Math.ceil(window.innerWidth * scale / 256) * 256));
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

export function ImagePreview({ recordId, native, active = true, maxDisplayHeight, overviewStage = false, detailScope = false, loadDelayMs = 0, intrinsicWidth, intrinsicHeight, vector = false, cacheBust, hibernateMs = IMAGE_HIBERNATE_MS, fallback, onImageLoad, onImageError, onEnlarge, enlargeLabel, t = fallbackTranslate }: {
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
  const [maxPixels, setMaxPixels] = useState(() => previewPixelLimit(overviewStage));
  const [maxHeight, setMaxHeight] = useState(() => previewHeightLimit(maxDisplayHeight));
  const versionKey = cacheBust !== undefined && cacheBust !== null ? String(cacheBust) : '';
  const scopeKey = detailScope ? ':d' : '';
  const cacheKey = versionKey ? `${recordId}:${maxHeight ?? 0}${scopeKey}:${versionKey}` : `${recordId}:${maxHeight ?? 0}${scopeKey}`;
  const warmUrl = native && mediaActive ? warmImageUrls.get(cacheKey) ?? null : null;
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
    putBounded(warmImageUrls, readyKey, readySrc);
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
      warmImageUrls.delete(cacheKey);
      reportedLoadRef.current = null;
      activeStateRef.current = null;
      setImageState(null);
      setFailedKey(null);
    }
  }, [mediaActive, cacheKey]);

  useEffect(() => {
    if (!visible || !mediaActive) return;
    const apply = () => {
      setMaxPixels(previewPixelLimit(overviewStage));
      setMaxHeight(previewHeightLimit(maxDisplayHeight));
    };
    apply();
    return subscribeViewportResize(apply);
  }, [visible, mediaActive, maxDisplayHeight, overviewStage]);

  useEffect(() => {
    if (!native || !mediaActive || !visible) return;
    const next = mediaImageUrl(recordId, maxPixels, maxHeight, cacheBust, detailScope);
    const commit = () => {
      setFailedKey((current) => (current === cacheKey ? null : current));
      const current = activeStateRef.current;
      if (current?.key === cacheKey && current.src === next) return;
      const nextLoaded = (current?.key === cacheKey && current.loaded) || warmImageUrls.get(cacheKey) === next;
      const nextState = { key: cacheKey, src: next, loaded: nextLoaded };
      activeStateRef.current = nextState;
      setImageState(nextState);
    };
    const isWarm = warmImageUrls.get(cacheKey) === next
      || (activeStateRef.current?.key === cacheKey && activeStateRef.current.src === next);
    if (isWarm || loadDelayMs <= 0) {
      commit();
      return;
    }
    const timer = window.setTimeout(commit, loadDelayMs);
    return () => window.clearTimeout(timer);
  }, [native, mediaActive, visible, recordId, cacheKey, maxPixels, maxHeight, cacheBust, detailScope, loadDelayMs]);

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

  const image = src
    ? <img
      ref={imgRef}
      src={src}
      width={boxDimensions?.width}
      height={boxDimensions?.height}
      data-intrinsic={boxDimensions && !onEnlarge ? 'true' : undefined}
      data-vector={vector ? 'true' : undefined}
      data-loading={imagePending && !onEnlarge ? 'true' : undefined}
      style={!onEnlarge ? boxStyle : undefined}
      crossOrigin={onImageLoad ? 'anonymous' : undefined}
      decoding="async"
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
    : <span className="clipboard-media-placeholder" role="img" aria-label={t('imageUnavailableAria')}><Image /></span>;

  return <span ref={element} className="clipboard-image-preview" data-overview-stage={overviewStage ? 'true' : undefined} data-tauri-drag-region={onEnlarge ? 'false' : undefined}>{image ? (onEnlarge ? <button type="button" className="clipboard-image-trigger" data-intrinsic={boxDimensions ? 'true' : undefined} data-vector={vector ? 'true' : undefined} data-loading={imagePending ? 'true' : undefined} style={boxStyle} data-tauri-drag-region="false" aria-label={enlargeLabel} onClick={() => { void onEnlarge(); }}>{image}{imagePending && <ActivityBeam label={t('working')} />}</button> : image) : failed ? fallbackNode : <span className="clipboard-media-placeholder" data-intrinsic={placeholderHasIntrinsic ? 'true' : undefined} style={placeholderStyle}>{mediaActive && visible && loadDelayMs <= 0 ? <ActivityBeam label={t('working')} /> : null}</span>}</span>;
}

export function FileIcon({ entry }: { entry: FileEntry }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => { setFailed(false); }, [entry.iconDataUrl]);
  return entry.iconDataUrl && !failed ? <img src={entry.iconDataUrl} decoding="async" alt="" onError={() => setFailed(true)} /> : entry.isDir ? <Folder aria-hidden="true" /> : <File aria-hidden="true" />;
}

function FallbackLayerIcon({ isDir, layer }: { isDir: boolean; layer: number }) {
  const id = useId();
  const docFront = `${id}-doc`;
  const docFold = `${id}-fold`;
  const folderTab = `${id}-tab`;
  const folderFront = `${id}-folder`;
  return <svg
    className="clipboard-file-icon-layer"
    data-layer={layer}
    data-is-dir={isDir}
    viewBox="0 0 24 24"
    fill="none"
    aria-hidden="true"
  >
    <defs>
      <linearGradient id={docFront} x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" stopColor="#FFFFFF" />
        <stop offset="100%" stopColor="#EFF3F7" />
      </linearGradient>
      <linearGradient id={docFold} x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stopColor="#E4EAF2" />
        <stop offset="100%" stopColor="#CBD5E1" />
      </linearGradient>
      <linearGradient id={folderTab} x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" stopColor="#4DB5FF" />
        <stop offset="100%" stopColor="#2B8EE8" />
      </linearGradient>
      <linearGradient id={folderFront} x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" stopColor="#82D4FF" />
        <stop offset="52%" stopColor="#4DB4FC" />
        <stop offset="100%" stopColor="#3296F0" />
      </linearGradient>
    </defs>
    {isDir ? <>
      <path d="M 3.8 4.4 H 8.7 C 9.55 4.4 10.15 4.8 10.7 5.5 L 11.25 6.2 C 11.55 6.55 11.95 6.75 12.45 6.75 H 20.2 A 2 2 0 0 1 22.2 8.75 V 18.2 A 2 2 0 0 1 20.2 20.2 H 3.8 A 2 2 0 0 1 1.8 18.2 V 6.4 A 2 2 0 0 1 3.8 4.4 Z" fill={`url(#${folderTab})`} />
      <rect x="1.8" y="7.7" width="20.4" height="12.5" rx="2" fill={`url(#${folderFront})`} stroke="rgba(18, 92, 168, 0.3)" strokeWidth="0.7" />
      <path d="M 3.3 8.45 H 20.7" stroke="#D2EEFF" strokeOpacity="0.82" strokeWidth="0.8" strokeLinecap="round" />
    </> : <>
      <path d="M 6.2 2.2 H 14.5 L 19.4 7.1 V 19.8 A 1.9 1.9 0 0 1 17.5 21.7 H 6.2 A 1.9 1.9 0 0 1 4.3 19.8 V 4.1 A 1.9 1.9 0 0 1 6.2 2.2 Z" fill={`url(#${docFront})`} stroke="rgba(71, 85, 105, 0.32)" strokeWidth="0.7" />
      <path d="M 14.5 2.2 V 5.7 A 1.4 1.4 0 0 0 15.9 7.1 H 19.4 Z" fill={`url(#${docFold})`} stroke="rgba(71, 85, 105, 0.22)" strokeWidth="0.55" strokeLinejoin="round" />
    </>}
  </svg>;
}

function StackLayerIcon({ item, layer }: { item: FilesPreviewIcon; layer: number }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => { setFailed(false); }, [item.iconDataUrl]);
  if (item.iconDataUrl && !failed) {
    return <img
      className="clipboard-file-icon-layer"
      data-layer={layer}
      data-is-dir={item.isDir}
      src={item.iconDataUrl}
      decoding="async"
      alt=""
      onError={() => setFailed(true)}
    />;
  }
  return <FallbackLayerIcon isDir={item.isDir} layer={layer} />;
}

export function FilesIconStack({ kind, icons, missing = false }: { kind: FilesIconKind; icons: FilesPreviewIcon[]; missing?: boolean }) {
  const layers = icons.slice(0, 3);
  const paintOrder = layers.map((item, layer) => ({ item, layer })).reverse();
  return <span
    className="clipboard-file-icon-stack"
    data-file-icon={kind}
    data-stack-count={layers.length}
    data-missing={missing || undefined}
    aria-hidden="true"
  >
    {paintOrder.map(({ item, layer }) => <StackLayerIcon key={`${layer}:${item.isDir}:${item.iconDataUrl ?? 'fallback'}`} item={item} layer={layer} />)}
  </span>;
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

export function FileList({ entries, totalCount, hasFiles, hasFolders, stackIcons }: {
  entries: FileEntry[];
  totalCount?: number;
  hasFiles?: boolean;
  hasFolders?: boolean;
  stackIcons?: FilesPreviewIcon[];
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
  const icons = resolveStackIcons(payload);
  const allMissing = resolvedTotal === entries.length && entries.every((entry) => !entry.exists);
  const single = resolvedTotal === 1 ? entries[0] : null;
  const hasMore = resolvedTotal > entries.length;
  return <span className="clipboard-files" data-file-kind={kind}>
    <span className="clipboard-file" data-missing={allMissing}>
      <FilesIconStack kind={kind} icons={icons} />
      <span className="clipboard-file-name">
        {single
          ? <span className="clipboard-file-name-item" data-missing={!single.exists || undefined}>{renderSingleFileName(single.name)}</span>
          : <>
            {entries.map((entry, index) => <Fragment key={`${index}:${entry.path}`}>
              {index > 0 && ', '}
              <span className="clipboard-file-name-item" data-missing={!entry.exists || undefined}>{entry.name}</span>
            </Fragment>)}
            {hasMore && ', …'}
          </>}
      </span>
    </span>
  </span>;
}

type MediaProps = { record: ClipboardRecord; native: boolean; active: boolean; maxDisplayHeight?: number; t?: Translate };

export function isSingleImage(entries: FileEntry[]) {
  return entries.length === 1 && entries[0].exists && !entries[0].isDir && entries[0].isImage && entries[0].previewable !== false;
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
  fallback,
}: {
  recordId: string;
  version?: number;
  vector?: boolean;
  native: boolean;
  active: boolean;
  visible: boolean;
  externalFailed?: boolean;
  onError?: () => void;
  fallback: ReactNode;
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

  const cacheKey = version !== undefined ? `${recordId}:file-thumb:${version}` : `${recordId}:file-thumb`;
  const [src, setSrc] = useState<string | null>(() => (native && active ? warmImageUrls.get(cacheKey) ?? null : null));
  const [localFailed, setLocalFailed] = useState(false);

  useEffect(() => {
    setSrc(native && mediaActiveRef.current ? warmImageUrls.get(cacheKey) ?? null : null);
    setLocalFailed(false);
  }, [recordId, cacheKey, native]);

  useEffect(() => {
    if (!mediaActive) {
      warmImageUrls.delete(cacheKey);
      setSrc(null);
      setLocalFailed(false);
    }
  }, [mediaActive, cacheKey]);

  useEffect(() => {
    if (!native || !mediaActive || !visible) return;
    const next = mediaImageUrl(recordId, 128, 64, version);
    setLocalFailed(false);
    setSrc((current) => (current === next ? current : next));
  }, [native, mediaActive, visible, recordId, version]);

  const failed = localFailed || externalFailed;
  if (!native || failed) return <>{fallback}</>;
  if (!src) return <span className="clipboard-row-icon clipboard-row-icon-loading" aria-hidden="true" />;
  return <span className="clipboard-file-thumb" data-vector={vector ? 'true' : undefined} aria-hidden="true">
    <img
      src={src}
      alt=""
      decoding="async"
      draggable={false}
      onLoad={() => { putBounded(warmImageUrls, cacheKey, src); }}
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
  icons,
  native,
  active,
  visible,
  thumbFailed = false,
  onThumbError,
}: {
  recordId: string;
  entry: FileEntry;
  icons: FilesPreviewIcon[];
  native: boolean;
  active: boolean;
  visible: boolean;
  thumbFailed?: boolean;
  onThumbError?: () => void;
}) {
  return <span className="clipboard-files" data-file-kind="image-file">
    <span className="clipboard-file" data-missing={!entry.exists}>
      <SingleImageFileThumb
        recordId={recordId}
        version={entry.mtimeMs}
        vector={isSvgFilePath(entry.path)}
        native={native}
        active={active}
        visible={visible}
        externalFailed={thumbFailed}
        onError={onThumbError}
        fallback={<FilesIconStack kind="file" icons={icons} />}
      />
      <span className="clipboard-file-name">
        <span className="clipboard-file-name-item" data-missing={!entry.exists || undefined}>
          {renderSingleFileName(entry.name)}
        </span>
      </span>
    </span>
  </span>;
}

export function useFilesPreview(record: ClipboardRecord, native: boolean, active: boolean, enabled = true) {
  const { element, visible } = useVisible(enabled && native && active);
  const cacheKey = `${record.id}:${record.text}`;
  const [preview, setPreview] = useState<FilesPreviewPayload | null>(() => (enabled && native ? filesPreviewCache.get(cacheKey) ?? null : null));
  const [failed, setFailed] = useState(false);
  const [thumbFailedKey, setThumbFailedKey] = useState<string | null>(null);
  const staleAfterInactive = useRef(false);
  const singleThumbKey = preview && preview.totalCount === 1 && isSingleImage(preview.entries)
    ? `${record.id}:${preview.entries[0].path}:${preview.entries[0].mtimeMs ?? ''}`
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
    const cached = native ? filesPreviewCache.get(cacheKey) : undefined;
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
      putBounded(filesPreviewCache, cacheKey, next);
      setPreview(next);
      setThumbFailedKey(null);
    }).catch(() => {
      if (disposed) return;
      if (!cached) setFailed(true);
    });
    return () => { disposed = true; };
  }, [enabled, native, visible, active, record.id, cacheKey]);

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
  fallback,
}: {
  recordId: string;
  preview: FilesPreviewPayload | null;
  native: boolean;
  active: boolean;
  visible: boolean;
  thumbFailed?: boolean;
  onThumbError?: () => void;
  fallback: ReactNode;
}) {
  if (!preview || preview.entries.length === 0) return <>{fallback}</>;
  const icons = resolveStackIcons(preview);
  const singleImageEntry = preview.totalCount === 1 && isSingleImage(preview.entries) ? preview.entries[0] : null;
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
      fallback={<FilesIconStack kind="file" icons={icons} />}
    />;
  }
  const resolvedTotal = Math.max(preview.totalCount, preview.entries.length);
  const allMissing = resolvedTotal === preview.entries.length && preview.entries.every((entry) => !entry.exists);
  return <FilesIconStack kind={resolveFilesIconKind(preview)} icons={icons} missing={allMissing} />;
}

export function FilesPreviewContent({
  recordId,
  preview,
  failed,
  native,
  active,
  visible,
  thumbFailed = false,
  onThumbError,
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
  t?: Translate;
}) {
  if (failed) {
    return <span className="clipboard-media-placeholder" role="img" aria-label={t('filesUnavailableAria')}><File /></span>;
  }
  if (!preview) {
    return <span className="clipboard-media-placeholder">{active && visible ? <ActivityBeam label={t('working')} /> : null}</span>;
  }
  const singleImageEntry = preview.totalCount === 1 && isSingleImage(preview.entries) ? preview.entries[0] : null;
  return singleImageEntry
    ? <SingleImageFileRow
      recordId={recordId}
      entry={singleImageEntry}
      icons={resolveStackIcons(preview)}
      native={native}
      active={active}
      visible={visible}
      thumbFailed={thumbFailed}
      onThumbError={onThumbError}
    />
    : <FileList entries={preview.entries} totalCount={preview.totalCount} hasFiles={preview.hasFiles} hasFolders={preview.hasFolders} stackIcons={preview.stackIcons} />;
}

function FilesPreview({ record, native, active, t = fallbackTranslate }: MediaProps) {
  const { element, visible, preview, failed, thumbFailed, markThumbFailed } = useFilesPreview(record, native, active);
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
      t={t}
    />
  </span>;
}

export function ClipboardMedia(props: MediaProps) {
  const maxDisplayHeight = props.maxDisplayHeight ?? DEFAULT_CLIPBOARD_IMAGE_HEIGHT;
  return props.record.kind === 'image'
    ? <ImagePreview recordId={props.record.id} native={props.native} active={props.active} maxDisplayHeight={maxDisplayHeight} t={props.t} />
    : <FilesPreview {...props} maxDisplayHeight={maxDisplayHeight} />;
}
