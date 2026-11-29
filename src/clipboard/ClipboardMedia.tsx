import { useEffect, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { File, Folder, Image } from 'lucide-react';
import { ActivityBeam } from '../shared/ActivityBeam';
import { DEFAULT_CLIPBOARD_IMAGE_HEIGHT } from '../shared/clipboardShortcuts';
import { translator, type Translate } from '../shared/i18n';
import type { ClipboardRecord } from './useClipboard';

const fallbackTranslate = translator('en');

export interface FileEntry { path: string; name: string; exists: boolean; isDir: boolean; isImage: boolean; iconDataUrl: string | null }
export const IMAGE_HIBERNATE_MS = 20_000;

const MAX_SESSION_MEDIA_CACHE = 256;
const filesPreviewCache = new Map<string, FileEntry[]>();
const warmImageUrls = new Map<string, string>();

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
}

export function mediaImageUrl(recordId: string, maxPixels: number, maxHeight?: number) {
  const base = typeof window !== 'undefined'
    && window.location.protocol === 'http:'
    && window.location.hostname.endsWith('.localhost')
    ? 'http://nami-media.localhost'
    : 'nami-media://localhost';
  const height = maxHeight ? `&h=${maxHeight}` : '';
  return `${base}/image/${encodeURIComponent(recordId)}?w=${maxPixels}${height}`;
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
    const observer = new IntersectionObserver((entries) => {
      const intersecting = entries.some((entry) => entry.isIntersecting);
      if (trackVisibility) setVisible(intersecting);
      else if (intersecting) { setVisible(true); observer.disconnect(); }
    });
    if (element.current) observer.observe(element.current);
    return () => observer.disconnect();
  }, [enabled, trackVisibility]);
  return { element, visible };
}

function previewPixelLimit() {
  const scale = Math.max(1, window.devicePixelRatio || 1);
  return Math.min(2048, Math.max(320, Math.ceil(window.innerWidth * scale / 256) * 256));
}

function previewHeightLimit(maxDisplayHeight?: number) {
  if (!maxDisplayHeight) return undefined;
  const scale = Math.max(1, window.devicePixelRatio || 1);
  return Math.min(2048, Math.max(32, Math.ceil(maxDisplayHeight * scale)));
}

export function ImagePreview({ recordId, native, active = true, maxDisplayHeight, hibernateMs = IMAGE_HIBERNATE_MS, fallback, onImageLoad, onEnlarge, enlargeLabel, t = fallbackTranslate }: {
  recordId: string;
  native: boolean;
  active?: boolean;
  maxDisplayHeight?: number;
  hibernateMs?: number;
  fallback?: ReactNode;
  onImageLoad?: (img: HTMLImageElement) => void;
  onEnlarge?: () => Promise<boolean> | void;
  enlargeLabel?: string;
  t?: Translate;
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
    const timer = window.setTimeout(() => setMediaActive(false), hibernateMs);
    return () => window.clearTimeout(timer);
  }, [active, mediaActive, hibernateMs]);

  const { element, visible } = useVisible(native && mediaActive, true);
  const [maxPixels, setMaxPixels] = useState(previewPixelLimit);
  const [maxHeight, setMaxHeight] = useState(() => previewHeightLimit(maxDisplayHeight));
  const cacheKey = `${recordId}:${maxHeight ?? 0}`;
  const [src, setSrc] = useState<string | null>(() => (native && active ? warmImageUrls.get(cacheKey) ?? null : null));
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setSrc(native && mediaActiveRef.current ? warmImageUrls.get(cacheKey) ?? null : null);
    setFailed(false);
  }, [recordId, cacheKey, native]);

  useEffect(() => {
    if (!mediaActive) {
      warmImageUrls.delete(cacheKey);
      setSrc(null);
      setFailed(false);
    }
  }, [mediaActive, cacheKey]);

  useEffect(() => {
    if (!visible || !mediaActive) return;
    let timer: number | null = null;
    const apply = () => {
      setMaxPixels(previewPixelLimit());
      setMaxHeight(previewHeightLimit(maxDisplayHeight));
    };
    apply();
    const onResize = () => {
      if (timer !== null) window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        timer = null;
        apply();
      }, 120);
    };
    window.addEventListener('resize', onResize);
    return () => {
      window.removeEventListener('resize', onResize);
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [visible, mediaActive, maxDisplayHeight]);

  useEffect(() => {
    if (!native || !mediaActive || !visible) return;
    const next = mediaImageUrl(recordId, maxPixels, maxHeight);
    setFailed(false);
    setSrc((current) => (current === next ? current : next));
  }, [native, mediaActive, visible, recordId, maxPixels, maxHeight]);

  const image = src
    ? <img src={src} crossOrigin={onImageLoad ? 'anonymous' : undefined} decoding="async" alt={t('clipboardImage')} onLoad={(event) => { putBounded(warmImageUrls, cacheKey, src); onImageLoad?.(event.currentTarget); }} onError={() => { warmImageUrls.delete(cacheKey); setSrc(null); setFailed(true); }} />
    : null;

  return <span ref={element} className="clipboard-image-preview" data-tauri-drag-region={onEnlarge ? 'false' : undefined}>{image ? (onEnlarge ? <button type="button" className="clipboard-image-trigger" data-tauri-drag-region="false" aria-label={enlargeLabel} onClick={() => { void onEnlarge(); }}>{image}</button> : image) : failed ? fallback ?? <span className="clipboard-media-placeholder" role="img" aria-label={t('imageUnavailableAria')}><Image /></span> : <span className="clipboard-media-placeholder">{mediaActive && visible ? <ActivityBeam label={t('working')} /> : null}</span>}</span>;
}

export function FileIcon({ entry }: { entry: FileEntry }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => { setFailed(false); }, [entry.iconDataUrl]);
  return entry.iconDataUrl && !failed ? <img src={entry.iconDataUrl} decoding="async" alt="" onError={() => setFailed(true)} /> : entry.isDir ? <Folder aria-hidden="true" /> : <File aria-hidden="true" />;
}

export function FileList({ entries, onReveal, revealLabel }: { entries: FileEntry[]; onReveal?: (index: number) => void; revealLabel?: string }) {
  return <span className="clipboard-files">{entries.map((entry, index) => {
    const content = <><FileIcon entry={entry} /><span className="clipboard-file-name">{entry.name}</span></>;
    const props = { className: 'clipboard-file', title: entry.path, 'data-missing': !entry.exists };
    return onReveal ? <button key={index} type="button" className="clipboard-file" data-missing={!entry.exists} data-tooltip={revealLabel ?? entry.path} aria-label={`${revealLabel}: ${entry.name}`} disabled={!entry.exists} onClick={() => onReveal(index)}>{content}</button>
      : <span key={index} {...props}>{content}</span>;
  })}</span>;
}

type MediaProps = { record: ClipboardRecord; native: boolean; active: boolean; maxDisplayHeight?: number; t?: Translate };

export function isSingleImage(entries: FileEntry[]) {
  return entries.length === 1 && entries[0].exists && !entries[0].isDir && entries[0].isImage;
}

function FilesPreview({ record, native, active, maxDisplayHeight = DEFAULT_CLIPBOARD_IMAGE_HEIGHT, t = fallbackTranslate }: MediaProps) {
  const { element, visible } = useVisible(native && active);
  const cacheKey = `${record.id}:${record.text}`;
  const [entries, setEntries] = useState<FileEntry[] | null>(() => (native ? filesPreviewCache.get(cacheKey) ?? null : null));
  const [failed, setFailed] = useState(false);
  const staleAfterInactive = useRef(false);
  useEffect(() => {
    if (!active) {
      staleAfterInactive.current = true;
      setFailed(false);
      // Keep mounted entries (and child <ImagePreview>) warm across brief inactivity so the
      // 20s image hibernation window can work; reclaim file metadata once hibernated.
      const timer = window.setTimeout(() => {
        filesPreviewCache.delete(cacheKey);
        setEntries(null);
      }, IMAGE_HIBERNATE_MS);
      return () => window.clearTimeout(timer);
    }
    const needsRevalidate = staleAfterInactive.current;
    const cached = native ? filesPreviewCache.get(cacheKey) : undefined;
    if (cached && !needsRevalidate) {
      setEntries(cached);
      setFailed(false);
      return;
    }
    if (cached) {
      setEntries(cached);
      setFailed(false);
    }
    if (!native || !visible) return;
    let disposed = false;
    setFailed(false);
    void invoke<FileEntry[]>('clipboard_files', { recordId: record.id }).then((files) => {
      if (disposed) return;
      staleAfterInactive.current = false;
      putBounded(filesPreviewCache, cacheKey, files);
      setEntries(files);
    }).catch(() => {
      if (disposed) return;
      if (!cached) setFailed(true);
    });
    return () => { disposed = true; };
  }, [native, visible, active, record.id, cacheKey]);
  const files = entries && <FileList entries={entries} />;
  return <span ref={element} className="clipboard-media">{failed ? <span className="clipboard-media-placeholder" role="img" aria-label={t('filesUnavailableAria')}><File /></span> : !entries ? <span className="clipboard-media-placeholder">{active && visible ? <ActivityBeam label={t('working')} /> : null}</span> : isSingleImage(entries) ? <ImagePreview recordId={record.id} native={native} active={active} maxDisplayHeight={maxDisplayHeight} fallback={files} t={t} /> : files}</span>;
}

export function ClipboardMedia(props: MediaProps) {
  const maxDisplayHeight = props.maxDisplayHeight ?? DEFAULT_CLIPBOARD_IMAGE_HEIGHT;
  return props.record.kind === 'image'
    ? <ImagePreview recordId={props.record.id} native={props.native} active={props.active} maxDisplayHeight={maxDisplayHeight} t={props.t} />
    : <FilesPreview {...props} maxDisplayHeight={maxDisplayHeight} />;
}
