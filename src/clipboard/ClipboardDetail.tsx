import { clipboardOpenTarget } from './openTarget';
import { memo, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { ViewProps } from '../App';
import { RecordActions } from '../shared/RecordActions';
import { RecordHeading } from '../shared/RecordHeading';
import { ActivityBeam } from '../shared/ActivityBeam';
import { HistoryList } from '../shared/HistoryList';
import { CLIPBOARD_DETAIL_ACTION_EVENT } from '../shared/clipboardRightKeys';
import { useClipboardEscape } from '../shared/clipboardEscape';
import { ClipboardDeleteConfirm, markedDeleteDescription } from './ClipboardDeleteConfirm';
import { ClipboardEditor } from './ClipboardEditor';
import { ImagePreview, isSingleImage, isSvgFilePath, type FileEntry } from './ClipboardMedia';
import { ClipboardDetailTranslate } from './ClipboardTranslatePane';
import { useClipboardTranslationSession } from './translationSession';
import {
  ClipboardColorCard,
  ClipboardCronCard,
  ClipboardDateTimeCard,
  ClipboardDecodedCard,
  ClipboardFilesCard,
  ClipboardImageDataPreview,
  ClipboardImagePalette,
  ClipboardImageQrBar,
  ClipboardJwtCard,
  ClipboardMathCard,
  ClipboardNumberCard,
  ClipboardTimestampCard,
  ClipboardUrlCard,
  resolveImageDataDimensions,
  type ImageDataViewMode,
  type JsonViewMode,
} from './ClipboardSmartDetail';
import { ClipboardTextPreview } from './ClipboardTextPreview';
import {
  clearDetailLinkPreviewCache,
  getCachedDetailLinkPreview,
  LINK_PREVIEW_DWELL_MS,
  normalizeLinkPreviewData,
  putCachedDetailLinkPreview,
  type LinkPreviewData,
  type LinkPreviewUpdatedPayload,
} from './linkPreview';
import { recognizeClipboardText } from './contentRecognition';
import { countUnicodeScalars } from './previewText';
import { resolveEmailProviderLabel } from './emailIcons';
import { extractImagePalette } from './imagePalette';
import { prepareSmartImageForEnlarge, rasterizeVectorImageForEnlarge } from './imageDataExport';
import { analyzeSmartDetail, formatLocalTimestamp, type SmartImageData } from './smartDetail';
import { resolveLanguage } from '../shared/i18n';
import { MAX_SPEECH_UTF16_LEN, type ClipboardResult } from '../shared/contracts';
import { isSpeakableLanguage, useSpeechPlayback } from '../shared/useSpeechPlayback';
import { classifyRecordTextSubtype, type ClipboardRecord, type ClipboardTextSubtype } from './useClipboard';
import './clipboard.css';

export interface LocalImagePreview {
  path: string;
  name: string;
  format: 'raster' | 'svg';
  mtimeMs?: number;
}

export interface ClipboardDetailData extends ClipboardRecord {
  width: number | null;
  height: number | null;
  size: number | null;
  characterCount: number | null;
  files: FileEntry[];
  localImage?: LocalImagePreview | null;
  imageIndexStatus?: 'unindexed' | 'pending' | 'failed' | 'empty' | 'indexed';
  ocrText?: string;
  openTargetKind?: 'file' | 'link' | 'email' | null;
  speechLanguage?: string | null;
}

const QR_PREVIEW_DWELL_MS = 150;
const MAX_DETAIL_CACHE_ENTRIES = 32;
const MAX_DETAIL_CACHE_BYTES = 8 * 1024 * 1024;

function estimateDetailCacheBytes(record: ClipboardDetailData): number {
  let total = (record.text.length + (record.ocrText?.length ?? 0) + (record.title?.length ?? 0)) * 2;
  for (const file of record.files) {
    total += (file.path.length + file.name.length + (file.iconDataUrl?.length ?? 0)) * 2;
  }
  return total;
}

function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes.toLocaleString('en')} B`;
  return bytes < 1024 * 1024 ? `${(bytes / 1024).toLocaleString('en', { maximumFractionDigits: 1 })} KB` : `${(bytes / (1024 * 1024)).toLocaleString('en', { maximumFractionDigits: 1 })} MB`;
}

function formatCopiedTime(value: string): string | null {
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return null;
  return formatLocalTimestamp(parsed);
}

function sameFileEntries(a: FileEntry[], b: FileEntry[]) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    const x = a[i];
    const y = b[i];
    if (
      x.path !== y.path
      || x.name !== y.name
      || x.exists !== y.exists
      || x.isDir !== y.isDir
      || x.isImage !== y.isImage
      || x.previewable !== y.previewable
      || x.accessDenied !== y.accessDenied
      || x.mtimeMs !== y.mtimeMs
      || x.iconDataUrl !== y.iconDataUrl
    ) return false;
  }
  return true;
}

function sameLocalImage(a: LocalImagePreview | null | undefined, b: LocalImagePreview | null | undefined) {
  if (a === b) return true;
  if (!a || !b) return false;
  return a.path === b.path && a.name === b.name && a.format === b.format && a.mtimeMs === b.mtimeMs;
}

function sameDetail(a: ClipboardDetailData, b: ClipboardDetailData) {
  return a.id === b.id
    && a.kind === b.kind
    && a.title === b.title
    && a.text === b.text
    && a.date === b.date
    && a.isFavorite === b.isFavorite
    && a.isPinned === b.isPinned
    && a.ocrText === b.ocrText
    && a.imageIndexStatus === b.imageIndexStatus
    && a.openTargetKind === b.openTargetKind
    && a.speechLanguage === b.speechLanguage
    && a.characterCount === b.characterCount
    && a.size === b.size
    && a.width === b.width
    && a.height === b.height
    && a.sourceApp?.name === b.sourceApp?.name
    && a.sourceApp?.iconDataUrl === b.sourceApp?.iconDataUrl
    && sameLocalImage(a.localImage, b.localImage)
    && sameFileEntries(a.files, b.files);
}

function LinkPreviewCover({ src, alt, onError }: { src: string; alt: string; onError: () => void }) {
  const imgRef = useRef<HTMLImageElement>(null);
  const [loaded, setLoaded] = useState(false);

  useLayoutEffect(() => {
    const img = imgRef.current;
    if (img && img.complete && img.naturalWidth > 0) setLoaded(true);
  }, [src]);

  return <div className="clipboard-link-preview-stage" data-loaded={loaded ? 'true' : undefined} data-tauri-drag-region="false">
    <img
      ref={imgRef}
      src={src}
      alt={alt}
      decoding="async"
      draggable={false}
      className="clipboard-link-preview-image"
      data-loaded={loaded ? 'true' : undefined}
      onLoad={() => setLoaded(true)}
      onError={onError}
    />
  </div>;
}

export const ClipboardDetail = memo(function ClipboardDetail({ snapshot, native, t, command }: ViewProps) {
  const id = snapshot.window.clipboardDetailId;
  const active = snapshot.window.clipboardVisible && snapshot.window.clipboardDetailVisible;
  const [detail, setDetail] = useState<ClipboardDetailData | null>(null);
  const [failed, setFailed] = useState<'unavailable' | 'retry' | null>(null);
  const [loading, setLoading] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [busy, setBusy] = useState(false);
  const [enlarging, setEnlarging] = useState(false);
  const [imageViewMode, setImageViewMode] = useState<'image' | 'text'>('image');
  const [jsonMode, setJsonMode] = useState<JsonViewMode>('pretty');
  const [imageDataMode, setImageDataMode] = useState<ImageDataViewMode>('preview');
  const [imageDataDims, setImageDataDims] = useState<{ width: number; height: number } | null>(null);
  const [qrCodes, setQrCodes] = useState<string[]>([]);
  const [imagePalette, setImagePalette] = useState<string[]>([]);
  const [localImageFailed, setLocalImageFailed] = useState(false);
  const [openTargetKind, setOpenTargetKind] = useState<'file' | 'link' | 'email' | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [editing, setEditing] = useState<{ id: string } | null>(null);
  const [resolvedSpeech, setResolvedSpeech] = useState<{ key: string; language: string | null } | null>(null);
  const [linkPreview, setLinkPreview] = useState<{ key: string; data: LinkPreviewData } | null>(null);
  const [linkPreviewLoading, setLinkPreviewLoading] = useState(false);
  const [linkPreviewImageFailed, setLinkPreviewImageFailed] = useState(false);
  const [linkPreviewCacheEpoch, setLinkPreviewCacheEpoch] = useState(0);
  const linkPreviewEnabled = snapshot.clipboardControls.linkPreviewEnabled !== false;
  const operation = useRef(0);
  const processing = useRef(false);
  const enlargingRef = useRef(false);
  const paletteRecord = useRef<string | null>(null);
  const previewImgRef = useRef<HTMLImageElement | null>(null);
  const panel = useRef<HTMLElement>(null);
  const returnFocusAction = useRef<'note' | 'delete' | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const pinned = useRef<HTMLDivElement>(null);
  const detailCacheRef = useRef(new Map<string, { record: ClipboardDetailData; bytes: number }>());
  const detailCacheBytesRef = useRef(0);
  const paletteCacheRef = useRef(new Map<string, string[]>());
  const speechLanguageCacheRef = useRef(new Map<string, { len: number; sample: string; language: string | null }>());
  const retainedActionsRef = useRef<{
    openTargetKind: 'file' | 'link' | 'email' | null;
    showCopy: boolean;
    showPaste: boolean;
    showSpeak: boolean;
    showTranslate: boolean;
  } | null>(null);
  const paletteTimerRef = useRef<number | null>(null);
  const clearDetailCache = () => {
    detailCacheRef.current.clear();
    detailCacheBytesRef.current = 0;
  };
  const deleteDetailCache = (recordId: string) => {
    const existing = detailCacheRef.current.get(recordId);
    if (!existing) return;
    detailCacheRef.current.delete(recordId);
    detailCacheBytesRef.current = Math.max(0, detailCacheBytesRef.current - existing.bytes);
  };
  const cachePut = (record: ClipboardDetailData) => {
    const cache = detailCacheRef.current;
    deleteDetailCache(record.id);
    const bytes = estimateDetailCacheBytes(record);
    if (bytes > MAX_DETAIL_CACHE_BYTES) return;
    cache.set(record.id, { record, bytes });
    detailCacheBytesRef.current += bytes;
    while (cache.size > MAX_DETAIL_CACHE_ENTRIES || detailCacheBytesRef.current > MAX_DETAIL_CACHE_BYTES) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      deleteDetailCache(oldest);
    }
  };
  const lastSessionRef = useRef<number | undefined>(undefined);
  useEffect(() => {
    const sessionChanged = lastSessionRef.current !== snapshot.window.recordsSession;
    lastSessionRef.current = snapshot.window.recordsSession;
    setEditing(null);
    if (!active) returnFocusAction.current = null;
    if (!active || sessionChanged) {
      clearDetailCache();
      paletteCacheRef.current.clear();
      speechLanguageCacheRef.current.clear();
      clearDetailLinkPreviewCache();
      setResolvedSpeech(null);
      setLinkPreview(null);
      setLinkPreviewLoading(false);
      setLinkPreviewImageFailed(false);
    }
  }, [active, snapshot.window.recordsSession]);
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const subscription = listen('clipboard_cache_cleared', () => {
      if (disposed) return;
      clearDetailCache();
      paletteCacheRef.current.clear();
      clearDetailLinkPreviewCache();
      setLinkPreview(null);
      setLinkPreviewLoading(false);
      setLinkPreviewImageFailed(false);
      setLinkPreviewCacheEpoch((value) => value + 1);
    });
    return () => {
      disposed = true;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native]);
  useEffect(() => {
    if (!linkPreviewEnabled) {
      clearDetailLinkPreviewCache();
      setLinkPreview(null);
      setLinkPreviewLoading(false);
      setLinkPreviewImageFailed(false);
    }
  }, [linkPreviewEnabled]);
  useEffect(() => () => {
    if (paletteTimerRef.current !== null) {
      window.clearTimeout(paletteTimerRef.current);
      paletteTimerRef.current = null;
    }
  }, []);
  useLayoutEffect(() => {
    if (editing !== null || confirmDelete || snapshot.window.recordsEditorOpen || !returnFocusAction.current) return;
    const actionType = returnFocusAction.current;
    returnFocusAction.current = null;
    const selector = actionType === 'note' ? '[data-action=note] button:not(:disabled)' : '[data-action=delete] button:not(:disabled)';
    const target = panel.current?.querySelector<HTMLElement>(selector) ?? panel.current;
    target?.focus({ preventScroll: true });
  });
  const [subAttempt, setSubAttempt] = useState(0);
  const subFailed = useRef(false);
  const loadDetailRef = useRef<((silent?: boolean) => Promise<void>) | null>(null);
  const changedListenerReady = useRef<Promise<void> | null>(null);
  useEffect(() => {
    if (!active || !native) {
      changedListenerReady.current = null;
      subFailed.current = false;
      return;
    }
    let disposed = false;
    subFailed.current = false;
    const subscription = listen('clipboard_changed', () => {
      if (!disposed) {
        clearDetailCache();
        void loadDetailRef.current?.(true);
      }
    });
    changedListenerReady.current = subscription.then(() => undefined, (error) => {
      if (!disposed) subFailed.current = true;
      throw error;
    });
    return () => {
      disposed = true;
      changedListenerReady.current = null;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [active, native, subAttempt]);
  useEffect(() => {
    ++operation.current; processing.current = false; enlargingRef.current = false; paletteRecord.current = null; previewImgRef.current = null;
    if (paletteTimerRef.current !== null) { window.clearTimeout(paletteTimerRef.current); paletteTimerRef.current = null; }
    setBusy(false); setEnlarging(false); setFailed(null); setConfirmDelete(false); setImageViewMode('image'); setJsonMode('pretty'); setImageDataMode('preview'); setImageDataDims(null); setQrCodes([]); setOpenTargetKind(null); setLocalImageFailed(false);
    list.current?.scrollTo(0, 0);
    if (!active || !native || !id) { loadDetailRef.current = null; setDetail(null); setLoading(false); setImagePalette([]); return; }
    const cachedPalette = paletteCacheRef.current.get(id);
    setImagePalette(cachedPalette ?? []);
    if (cachedPalette) paletteRecord.current = id;
    let disposed = false;
    let request = 0;
    const load = async (silent = false) => {
      if (disposed) return;
      const current = ++request;
      if (!silent) {
        setLoading(true);
        setFailed(null);
      }
      try {
        const value = await invoke<ClipboardDetailData>('clipboard_record_detail', { recordId: id });
        if (!disposed && current === request) {
          cachePut(value);
          setDetail((prev) => {
            if (prev && sameDetail(prev, value)) return prev;
            if (prev && (prev.kind !== value.kind || prev.size !== value.size)) {
              paletteCacheRef.current.delete(value.id);
              paletteRecord.current = null;
            }
            return value;
          });
          setFailed(null);
        }
      } catch (error) {
        if (!disposed && current === request) {
          deleteDetailCache(id);
          setDetail(null);
          setFailed((error instanceof Error ? error.message : error) === 'not_found' ? 'unavailable' : 'retry');
        }
      } finally { if (!disposed && current === request) setLoading(false); }
    };
    loadDetailRef.current = load;
    const cached = attempt === 0 && !subFailed.current ? detailCacheRef.current.get(id)?.record : undefined;
    const ready = changedListenerReady.current ?? Promise.resolve();
    if (cached) {
      setDetail(cached);
      setLoading(false);
      void ready.then(() => load(true)).catch(() => {});
    } else {
      setLoading(true);
      void ready.then(() => load(false)).catch(() => { if (!disposed) { setDetail(null); setFailed('retry'); setLoading(false); } });
    }
    return () => { disposed = true; if (loadDetailRef.current === load) loadDetailRef.current = null; ++operation.current; };
  }, [id, active, native, snapshot.window.recordsSession, attempt]);
  const cachedForId = active && native && id && attempt === 0 && !subFailed.current ? detailCacheRef.current.get(id)?.record ?? null : null;
  const shown = active && !failed ? (detail?.id === id ? detail : cachedForId ?? detail) : null;
  const current = shown?.id === id ? shown : null;
  const localImageVersion = current?.kind === 'text'
    ? (current.localImage ? `${current.localImage.path}:${current.localImage.mtimeMs ?? ''}` : null)
    : current?.kind === 'files' && current.files.length === 1
      ? `${current.files[0].path}:${current.files[0].mtimeMs ?? ''}:${current.files[0].previewable ?? ''}`
      : null;
  useEffect(() => {
    setLocalImageFailed(false);
    previewImgRef.current = null;
  }, [localImageVersion]);
  const singleImage = shown?.kind === 'image' || (shown?.kind === 'files' && isSingleImage(shown.files) && !localImageFailed);
  const smart = useMemo(() => (current?.kind === 'text' ? analyzeSmartDetail(current.text) : null), [current?.kind, current?.text]);
  const recognizedText = useMemo(
    () => (current?.kind === 'text' ? recognizeClipboardText(current.text) : null),
    [current?.kind, current?.text],
  );
  const effectiveTextSubtype: ClipboardTextSubtype | null = current?.kind === 'text'
    ? (recognizedText?.match.kind === 'link' || recognizedText?.match.kind === 'email' || recognizedText?.match.kind === 'color'
      ? recognizedText.match.kind
      : (current.textSubtype ?? null))
    : null;
  const isLinkRecord = current?.kind === 'text' && effectiveTextSubtype === 'link';
  const isHttpLinkRecord = isLinkRecord
    && (recognizedText?.match.kind === 'link' ? recognizedText.match.httpPreviewable : true);
  const textLocalImage = Boolean(
    current?.kind === 'text'
    && current.localImage
    && !localImageFailed
    && smart?.kind !== 'imageData'
    && !isLinkRecord,
  );
  const hasAnyImagePreview = Boolean(singleImage || textLocalImage);
  const displayedText = current?.kind === 'text' && smart?.kind === 'json'
    ? (jsonMode === 'pretty' ? smart.pretty : jsonMode === 'minified' ? smart.minified : current.text)
    : current?.text ?? '';
  const imageDataSrc = smart?.kind === 'imageData' ? smart.src : null;
  useEffect(() => { setImageDataDims(null); }, [imageDataSrc]);
  useEffect(() => {
    if (!active || !native || !current || current.kind !== 'text' || !snapshot.capabilities.clipboardOpenTarget) { setOpenTargetKind(null); return; }
    if (current.openTargetKind !== undefined) {
      setOpenTargetKind(current.openTargetKind === 'file' || current.openTargetKind === 'link' || current.openTargetKind === 'email' ? current.openTargetKind : null);
      return;
    }
    let disposed = false;
    void clipboardOpenTarget(current.id, false)
      .then((kind) => { if (!disposed) setOpenTargetKind(kind === 'file' || kind === 'link' || kind === 'email' ? kind : null); })
      .catch(() => { if (!disposed) setOpenTargetKind(null); });
    return () => { disposed = true; };
  }, [active, native, current?.id, current?.kind, current?.text, current?.openTargetKind, snapshot.capabilities.clipboardOpenTarget]);
  useEffect(() => {
    if (!hasAnyImagePreview) { paletteRecord.current = null; setImagePalette([]); }
  }, [hasAnyImagePreview]);
  useEffect(() => {
    if (!active || !native || !current || current.kind !== 'image' || !snapshot.capabilities.imageOcr) { setQrCodes([]); return; }
    let disposed = false;
    const timer = window.setTimeout(() => {
      void invoke<string[]>('clipboard_image_qr_codes', { recordId: current.id })
        .then((codes) => { if (!disposed) setQrCodes(Array.isArray(codes) ? codes : []); })
        .catch(() => { if (!disposed) setQrCodes([]); });
    }, QR_PREVIEW_DWELL_MS);
    return () => { disposed = true; window.clearTimeout(timer); };
  }, [active, native, current?.id, current?.kind, snapshot.capabilities.imageOcr, snapshot.window.recordsSession]);
  async function openCurrentTarget(): Promise<boolean> {
    if (!current || loading) return false;
    const revision = operation.current;
    try {
      await clipboardOpenTarget(current.id, true);
      return operation.current === revision;
    } catch {
      return false;
    }
  }
  async function copyDerivedText(text: string, sourceRecordId?: string) {
    if (!native || !current || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    try {
      await invoke('clipboard_text_copy', sourceRecordId ? { text, sourceRecordId } : { text });
      return operation.current === revision;
    } catch {
      return false;
    }
  }
  async function pasteDerivedText(text: string, sourceRecordId?: string): Promise<boolean> {
    if (!native || !current || !snapshot.capabilities.autoPaste || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    try {
      const result = await invoke<ClipboardResult>('clipboard_text_paste', sourceRecordId ? { text, sourceRecordId } : { text });
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      return false;
    }
  }
  async function openQrUrl(url: string): Promise<boolean> {
    if (!native || !snapshot.capabilities.clipboardOpenTarget) return false;
    const revision = operation.current;
    try {
      await invoke('clipboard_open_url', { url });
      return operation.current === revision;
    } catch {
      return false;
    }
  }
  async function enlargeRecordImage(recordId: string): Promise<boolean> {
    if (!native || !current || loading || enlargingRef.current || !snapshot.capabilities.nativeChrome) return false;
    const revision = operation.current;
    enlargingRef.current = true;
    setEnlarging(true);
    try {
      await invoke('clipboard_image_enlarge', { recordId });
      return operation.current === revision;
    } catch {
      return false;
    } finally {
      if (operation.current === revision) {
        enlargingRef.current = false;
        setEnlarging(false);
      }
    }
  }
  async function enlargeLocalSvgImage(img: HTMLImageElement | null, width?: number | null, height?: number | null): Promise<boolean> {
    if (!native || !current || loading || enlargingRef.current || !snapshot.capabilities.nativeChrome || !img) return false;
    const revision = operation.current;
    enlargingRef.current = true;
    setEnlarging(true);
    try {
      const prepared = rasterizeVectorImageForEnlarge(img, width, height);
      if (operation.current !== revision) return false;
      await invoke('clipboard_data_image_enlarge', {
        imageBase64: prepared.imageBase64,
        naturalWidth: prepared.naturalWidth ?? null,
        naturalHeight: prepared.naturalHeight ?? null,
        vector: true,
      });
      return operation.current === revision;
    } catch {
      return false;
    } finally {
      if (operation.current === revision) {
        enlargingRef.current = false;
        setEnlarging(false);
      }
    }
  }
  async function enlargeSmartImage(imageData: SmartImageData, img: HTMLImageElement | null): Promise<boolean> {
    if (!native || !current || loading || enlargingRef.current || !snapshot.capabilities.nativeChrome) return false;
    const revision = operation.current;
    enlargingRef.current = true;
    setEnlarging(true);
    try {
      const prepared = await prepareSmartImageForEnlarge(imageData, img);
      if (operation.current !== revision) return false;
      await invoke('clipboard_data_image_enlarge', {
        imageBase64: prepared.imageBase64,
        naturalWidth: prepared.naturalWidth ?? null,
        naturalHeight: prepared.naturalHeight ?? null,
        vector: prepared.vector,
      });
      return operation.current === revision;
    } catch {
      return false;
    } finally {
      if (operation.current === revision) {
        enlargingRef.current = false;
        setEnlarging(false);
      }
    }
  }
  async function revealFile(index: number): Promise<boolean> {
    if (!current || loading) return false;
    const revision = operation.current;
    try {
      await clipboardOpenTarget(current.id, true, index);
      return operation.current === revision;
    } catch {
      return false;
    }
  }
  async function action(type: 'translate' | 'favorite' | 'pin' | 'delete'): Promise<boolean> {
    const process = type === 'translate';
    if (!current || loading || processing.current && (process || type === 'delete')) return false;
    const revision = operation.current;
    if (process) { processing.current = true; setBusy(true); }
    try {
      if (process) await invoke('clipboard_record_process', { recordId: current.id, action: type });
      else await invoke('clipboard_record_update', { recordId: current.id, action: type });
      return operation.current === revision;
    } catch {
      return false;
    } finally {
      if (process && operation.current === revision) { processing.current = false; setBusy(false); }
    }
  }
  async function exitDetailMode(): Promise<boolean> {
    if (!id || processing.current) return false;
    const revision = operation.current;
    processing.current = true;
    setBusy(true);
    try {
      await command('clipboard_detail_mode_exit');
      return operation.current === revision;
    } finally {
      if (operation.current === revision) { processing.current = false; setBusy(false); }
    }
  }
  function requestDelete() {
    if (!current || loading || processing.current) return;
    if (current.isFavorite || current.isPinned) setConfirmDelete(true);
    else void action('delete');
  }
  const handleDetailAction = useEffectEvent((event: Event) => {
    if (!active) return;
    const actionType = (event as CustomEvent<'note' | 'delete'>).detail;
    if (actionType !== 'note' && actionType !== 'delete') return;
    event.preventDefault();
    if (!current || loading || editing !== null || confirmDelete || snapshot.window.recordsEditorOpen) return;
    if (actionType === 'note') {
      setConfirmDelete(false);
      setEditing({ id: current.id });
    } else {
      if (processing.current) return;
      requestDelete();
    }
  });
  useEffect(() => {
    if (!active) return;
    const listener = (event: Event) => handleDetailAction(event);
    window.addEventListener(CLIPBOARD_DETAIL_ACTION_EVENT, listener);
    return () => window.removeEventListener(CLIPBOARD_DETAIL_ACTION_EVENT, listener);
  }, [active]);
  useClipboardEscape({
    active,
    windowState: snapshot.window,
    command,
    localModalOpen: editing !== null || confirmDelete,
  });
  const canCopyDerived = native && current !== null && snapshot.capabilities.clipboardWrite;
  const canPasteDerived = native && current !== null && snapshot.capabilities.autoPaste && snapshot.capabilities.clipboardWrite;
  const translateActive = Boolean(
    active
    && snapshot.window.clipboardDetailVisible
    && snapshot.window.clipboardDetailTranslate
    && id !== null,
  );
  const translationSession = useClipboardTranslationSession({
    snapshot,
    command,
    native,
    active,
    translateActive,
    recordId: id ?? null,
    openNamiToTranslate: t('openNamiToTranslate'),
    clipboardReadError: t('clipboardReadError'),
  });
  const translateBusy = Boolean(translateActive && translationSession.entry?.translating);
  const ocrText = current?.kind === 'image' ? (current.ocrText ?? '') : '';
  const hasOcrText = Boolean(ocrText.trim());
  const showingImageText = Boolean(current?.kind === 'image' && hasOcrText && imageViewMode === 'text');
  const canTranslate = current?.kind === 'text'
    ? Boolean(current.text.trim()) && effectiveTextSubtype === null
    : showingImageText;
  const ocrSmart = useMemo(
    () => (current?.kind === 'image' && hasOcrText ? analyzeSmartDetail(ocrText) : null),
    [current?.kind, hasOcrText, ocrText],
  );
  const ocrRecognized = useMemo(
    () => (current?.kind === 'image' && hasOcrText ? recognizeClipboardText(ocrText) : null),
    [current?.kind, hasOcrText, ocrText],
  );
  useEffect(() => {
    if (current?.kind === 'text') translationSession.invalidateIfTextChanged(current.id, current.text);
  }, [current?.id, current?.kind, current?.text, translationSession.invalidateIfTextChanged]);
  useEffect(() => { list.current?.scrollTo(0, 0); }, [showingImageText]);
  const enlargeInteractive = native && current !== null && !loading;
  const language = resolveLanguage(snapshot.locale);
  const mac = snapshot.capabilities.platform === 'macos';
  const effectiveOpenTarget = current?.kind === 'text' && snapshot.capabilities.clipboardOpenTarget && current.openTargetKind !== undefined
    ? (current.openTargetKind === 'file' || current.openTargetKind === 'link' || current.openTargetKind === 'email' ? current.openTargetKind : null)
    : openTargetKind;
  const detailSpeech = useSpeechPlayback({
    native,
    enabled: snapshot.capabilities.speech,
    active: active && !translateActive,
  });
  const speakProbeText = !translateActive && current && !loading
    ? (current.kind === 'text'
      ? (effectiveTextSubtype === null && smart === null && recognizedText?.match.kind === 'plain' && effectiveOpenTarget === null ? current.text : '')
      : current.kind === 'image' && hasOcrText
        ? (ocrSmart === null && ocrRecognized?.match.kind === 'plain' ? ocrText : '')
        : '')
    : '';
  const speakProbeEligible = Boolean(
    active
    && !translateActive
    && native
    && snapshot.capabilities.speech
    && current
    && speakProbeText.trim()
    && speakProbeText.length <= MAX_SPEECH_UTF16_LEN,
  );
  const showingSpeakSurface = current?.kind === 'text' || showingImageText;
  const speakCandidateText = showingSpeakSurface ? speakProbeText : '';
  const speakEligible = speakProbeEligible && showingSpeakSurface;
  const speechProbeMode: 'text' | 'ocr' | 'none' = speakProbeEligible
    ? (current?.kind === 'image' ? 'ocr' : 'text')
    : 'none';
  const speechTargetMode: 'text' | 'ocr' | 'none' = speakEligible
    ? (showingImageText ? 'ocr' : 'text')
    : 'none';
  const speakSampleKey = speakProbeEligible ? speakProbeText.trim().slice(0, 512) : '';
  const speakCacheSlot = speakProbeEligible && current ? `${current.id}:${speechProbeMode}` : '';
  const speakCacheKey = speakCacheSlot ? `${speakCacheSlot}:${speakProbeText.length}:${speakSampleKey}` : '';
  const inlineSpeechLanguage = current?.speechLanguage;
  const previousSpeechTarget = useRef<{
    id: string | null;
    mode: 'text' | 'ocr' | 'none';
    text: string;
    recordsSession: number | undefined;
  } | null>(null);
  useEffect(() => {
    const next = {
      id: current?.id ?? null,
      mode: speechTargetMode,
      text: speakCandidateText,
      recordsSession: snapshot.window.recordsSession,
    };
    const prev = previousSpeechTarget.current;
    previousSpeechTarget.current = next;
    if (
      prev
      && (prev.id !== next.id
        || prev.mode !== next.mode
        || prev.text !== next.text
        || prev.recordsSession !== next.recordsSession)
    ) {
      detailSpeech.stopSpeech();
    }
  }, [current?.id, speechTargetMode, speakCandidateText, snapshot.window.recordsSession, detailSpeech.stopSpeech]);
  const previousVoiceRefreshSeq = useRef(detailSpeech.voiceRefreshSeq);
  useEffect(() => {
    const voiceRefreshed = previousVoiceRefreshSeq.current !== detailSpeech.voiceRefreshSeq;
    if (voiceRefreshed) {
      previousVoiceRefreshSeq.current = detailSpeech.voiceRefreshSeq;
      speechLanguageCacheRef.current.clear();
    }
    if (!speakProbeEligible || !speakCacheSlot || !speakCacheKey) return;
    if (!voiceRefreshed && inlineSpeechLanguage !== undefined) {
      const nextLanguage = isSpeakableLanguage(inlineSpeechLanguage) ? inlineSpeechLanguage : null;
      const cache = speechLanguageCacheRef.current;
      cache.delete(speakCacheSlot);
      cache.set(speakCacheSlot, { len: speakProbeText.length, sample: speakSampleKey, language: nextLanguage });
      if (cache.size > 32) {
        const oldest = cache.keys().next().value;
        if (oldest !== undefined) cache.delete(oldest);
      }
      return;
    }
    const cached = speechLanguageCacheRef.current.get(speakCacheSlot);
    if (cached && cached.len === speakProbeText.length && cached.sample === speakSampleKey) {
      setResolvedSpeech((prev) => (prev?.key === speakCacheKey && prev.language === cached.language ? prev : { key: speakCacheKey, language: cached.language }));
      return;
    }
    let cancelled = false;
    const probeText = speakProbeText.trim().slice(0, 4096);
    void invoke<string | null>(
      'speech_resolve_language',
      voiceRefreshed ? { text: probeText, refresh: true } : { text: probeText },
    )
      .then((resolved) => {
        if (cancelled) return;
        const nextLanguage = isSpeakableLanguage(resolved) ? resolved : null;
        const cache = speechLanguageCacheRef.current;
        cache.delete(speakCacheSlot);
        cache.set(speakCacheSlot, { len: speakProbeText.length, sample: speakSampleKey, language: nextLanguage });
        if (cache.size > 32) {
          const oldest = cache.keys().next().value;
          if (oldest !== undefined) cache.delete(oldest);
        }
        setResolvedSpeech({ key: speakCacheKey, language: nextLanguage });
      })
      .catch(() => {
        if (!cancelled) setResolvedSpeech({ key: speakCacheKey, language: null });
      });
    return () => { cancelled = true; };
  }, [speakProbeEligible, speakCacheSlot, speakCacheKey, speakProbeText, speakSampleKey, inlineSpeechLanguage, detailSpeech.voiceRefreshSeq]);
  const cachedSpeechEntry = speakCacheSlot ? speechLanguageCacheRef.current.get(speakCacheSlot) : undefined;
  const cachedSpeechLanguage = cachedSpeechEntry
    && cachedSpeechEntry.len === speakProbeText.length
    && cachedSpeechEntry.sample === speakSampleKey
    ? cachedSpeechEntry.language
    : undefined;
  const resolvedSpeechLanguage = !speakProbeEligible
    ? null
    : cachedSpeechLanguage !== undefined
      ? cachedSpeechLanguage
      : resolvedSpeech?.key === speakCacheKey
        ? resolvedSpeech.language
        : inlineSpeechLanguage !== undefined
          ? (isSpeakableLanguage(inlineSpeechLanguage) ? inlineSpeechLanguage : null)
          : null;
  const canSpeakDetail = Boolean(speakEligible && current && isSpeakableLanguage(resolvedSpeechLanguage));
  const isSpeakingDetail = detailSpeech.speechState.speaking
    && detailSpeech.speechState.scope === 'clipboard'
    && detailSpeech.speechState.recordId === current?.id
    && detailSpeech.speechState.tab === 'detail';
  function toggleDetailSpeech() {
    if (!native || !snapshot.capabilities.speech) return;
    if (isSpeakingDetail) {
      detailSpeech.stopSpeech();
      return;
    }
    if (!canSpeakDetail || !current || !isSpeakableLanguage(resolvedSpeechLanguage)) return;
    void detailSpeech.speak({
      text: speakCandidateText,
      language: resolvedSpeechLanguage,
      scope: 'clipboard',
      recordId: current.id,
      tab: 'detail',
    });
  }
  const showingJsonDerived = Boolean(
    current?.kind === 'text'
    && smart?.kind === 'json'
    && (jsonMode === 'pretty' || jsonMode === 'minified'),
  );
  const derivedActionText = showingImageText ? ocrText : showingJsonDerived ? displayedText : null;
  const derivedCopySourceId = showingImageText && current ? current.id : undefined;
  const switchingCold = Boolean(loading && !current && shown !== null && !translateActive);
  if (!active || translateActive || failed || !shown) {
    retainedActionsRef.current = null;
  } else if (current && !loading) {
    retainedActionsRef.current = {
      openTargetKind: effectiveOpenTarget,
      showCopy: Boolean(derivedActionText !== null && canCopyDerived),
      showPaste: Boolean(derivedActionText !== null && canPasteDerived),
      showSpeak: canSpeakDetail,
      showTranslate: Boolean(canTranslate),
    };
  }
  const retainedActions = switchingCold ? retainedActionsRef.current : null;
  const toolbarOpenTargetKind = switchingCold ? (retainedActions?.openTargetKind ?? null) : effectiveOpenTarget;
  const openTargetAction = shown && toolbarOpenTargetKind ? {
    kind: toolbarOpenTargetKind,
    label: toolbarOpenTargetKind === 'file' ? t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager')
      : toolbarOpenTargetKind === 'link' ? t('clipboardQrOpenLink') : t('clipboardOpenEmail'),
    onClick: () => openCurrentTarget(),
  } : undefined;
  const showToolbarCopy = switchingCold ? Boolean(retainedActions?.showCopy) : Boolean(derivedActionText !== null && canCopyDerived);
  const showToolbarPaste = switchingCold ? Boolean(retainedActions?.showPaste) : Boolean(derivedActionText !== null && canPasteDerived);
  const showToolbarSpeak = switchingCold ? Boolean(retainedActions?.showSpeak) : canSpeakDetail;
  const showToolbarTranslate = switchingCold ? Boolean(retainedActions?.showTranslate) : Boolean(canTranslate);
  const linkPreviewKey = active && native && linkPreviewEnabled && isHttpLinkRecord && current && !translateActive
    ? `${linkPreviewCacheEpoch}:${current.id}:${current.text}`
    : null;
  const activeLinkPreviewTargetRef = useRef<{
    key: string;
    recordId: string;
    inFlight: boolean;
    completedByEvent: boolean;
  } | null>(null);
  useEffect(() => {
    if (!active || !native) return;
    let disposed = false;
    const subscription = listen<LinkPreviewUpdatedPayload>('clipboard_link_preview_updated', ({ payload }) => {
      if (disposed || !payload) return;
      const target = activeLinkPreviewTargetRef.current;
      if (!target || payload.recordId !== target.recordId) return;
      target.inFlight = false;
      target.completedByEvent = true;
      const normalized = normalizeLinkPreviewData(payload, false);
      putCachedDetailLinkPreview(target.key, normalized);
      setLinkPreview({ key: target.key, data: normalized });
      setLinkPreviewLoading(false);
    });
    return () => {
      disposed = true;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [active, native]);
  useEffect(() => {
    setLinkPreviewImageFailed(false);
    if (!linkPreviewKey || !current) {
      activeLinkPreviewTargetRef.current = null;
      setLinkPreview(null);
      setLinkPreviewLoading(false);
      return;
    }
    const cached = getCachedDetailLinkPreview(linkPreviewKey);
    if (cached) {
      activeLinkPreviewTargetRef.current = null;
      setLinkPreview({ key: linkPreviewKey, data: cached });
      setLinkPreviewLoading(false);
      return;
    }
    const target = {
      key: linkPreviewKey,
      recordId: current.id,
      inFlight: false,
      completedByEvent: false,
    };
    activeLinkPreviewTargetRef.current = target;
    setLinkPreview(null);
    setLinkPreviewLoading(false);
    let disposed = false;
    const recordId = current.id;
    const keyAtStart = linkPreviewKey;
    const timer = window.setTimeout(() => {
      if (disposed) return;
      target.inFlight = true;
      setLinkPreviewLoading(true);
      void invoke<LinkPreviewData>('clipboard_link_preview_get', { recordId })
        .then((result) => {
          if (disposed || target.completedByEvent) return;
          const imagePending = Boolean(result?.imagePending);
          const normalized = normalizeLinkPreviewData(result, imagePending);
          setLinkPreview({ key: keyAtStart, data: normalized });
          if (!imagePending) {
            target.inFlight = false;
            putCachedDetailLinkPreview(keyAtStart, normalized);
            setLinkPreviewLoading(false);
          }
        })
        .catch(() => {
          if (!disposed && !target.completedByEvent) {
            target.inFlight = false;
            setLinkPreview(null);
            setLinkPreviewLoading(false);
          }
        });
    }, LINK_PREVIEW_DWELL_MS);
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      if (activeLinkPreviewTargetRef.current === target) {
        activeLinkPreviewTargetRef.current = null;
      }
      if (target.inFlight) {
        target.inFlight = false;
        void invoke('clipboard_link_preview_cancel').catch(() => {});
      }
    };
  }, [linkPreviewKey, current?.id]);
  const activeLinkPreview = linkPreviewKey && linkPreview?.key === linkPreviewKey ? linkPreview.data : null;
  const activeLinkPreviewImage = activeLinkPreview?.imageUrl && !linkPreviewImageFailed ? activeLinkPreview.imageUrl : null;
  const activeLinkPreviewTitle = activeLinkPreview?.title ?? null;
  const activeLinkPreviewFinalUrl = activeLinkPreview?.finalUrl ?? null;
  const emailDomain = recognizedText?.match.kind === 'email' ? recognizedText.match.domain : null;
  const detailTypeLabel = !current
    ? null
    : current.kind === 'image'
      ? t('clipboardImage')
      : current.kind === 'files'
        ? t(current.files.length > 1 ? 'clipboardFiles' : 'clipboardFile')
        : effectiveTextSubtype === 'link'
          ? t('clipboardFormatLink')
          : effectiveTextSubtype === 'email'
            ? (resolveEmailProviderLabel(emailDomain, t.locale) ?? t('clipboardFormatEmail'))
            : effectiveTextSubtype === 'color'
              ? t('clipboardFormatColor')
              : t('text');
  const hideTextImageMeta = current?.kind === 'text' && localImageFailed;
  const detailDimensions = showingImageText || hideTextImageMeta
    ? null
    : current?.width != null && current?.height != null
      ? { width: current.width, height: current.height }
      : smart?.kind === 'imageData'
        ? resolveImageDataDimensions(smart, imageDataDims)
        : null;
  const detailBytesLabel = showingImageText || hideTextImageMeta
    ? null
    : current?.size != null
      ? formatSize(current.size)
      : smart?.kind === 'imageData'
        ? formatSize(smart.estimatedBytes)
        : null;
  const detailSizeLabel = detailDimensions && detailBytesLabel
    ? `${detailDimensions.width} × ${detailDimensions.height} · ${detailBytesLabel}`
    : detailDimensions
      ? `${detailDimensions.width} × ${detailDimensions.height}`
      : detailBytesLabel;
  const copiedTimeLabel = current ? formatCopiedTime(current.date) : null;
  const toolbarModeKey = current?.id ?? '';
  const toolbarMode = smart?.kind === 'json'
    ? <div key={`${toolbarModeKey}:json`} className="clipboard-detail-mode" role="group" aria-label="JSON" data-tauri-drag-region="false">
      <button key="pretty" type="button" aria-pressed={jsonMode === 'pretty'} onClick={() => setJsonMode('pretty')}>{t('clipboardJsonFormat')}</button>
      <button key="minified" type="button" aria-pressed={jsonMode === 'minified'} onClick={() => setJsonMode('minified')}>{t('clipboardJsonMinify')}</button>
      <button key="original" type="button" aria-pressed={jsonMode === 'original'} onClick={() => setJsonMode('original')}>{t('clipboardJsonOriginal')}</button>
    </div>
    : smart?.kind === 'imageData'
      ? <div key={`${toolbarModeKey}:imageData`} className="clipboard-detail-mode" role="group" aria-label={smart.format} data-tauri-drag-region="false">
        <button key="preview" type="button" aria-pressed={imageDataMode === 'preview'} onClick={() => setImageDataMode('preview')}>{t('clipboardImagePreview')}</button>
        <button key="source" type="button" aria-pressed={imageDataMode === 'source'} onClick={() => setImageDataMode('source')}>{t('clipboardImageSource')}</button>
      </div>
      : current?.kind === 'image' && hasOcrText
        ? <div key={`${toolbarModeKey}:image`} className="clipboard-detail-mode" role="group" aria-label={t('clipboardImageViewMode')} data-tauri-drag-region="false">
          <button key="image" type="button" data-tab="image" aria-pressed={!showingImageText} onClick={() => setImageViewMode('image')}>{t('clipboardImage')}</button>
          <button key="text" type="button" data-tab="text" aria-pressed={showingImageText} onClick={() => setImageViewMode('text')}>{t('text')}</button>
        </div>
        : null;
  const ocrCharacterCount = useMemo(
    () => (showingImageText ? countUnicodeScalars(ocrText) : null),
    [showingImageText, ocrText],
  );
  const isCurrentLocalSvg = Boolean(
    (current?.kind === 'text' && current.localImage?.format === 'svg')
    || (current?.kind === 'files' && current.files.length === 1 && isSvgFilePath(current.files[0].path)),
  );
  const handlePreviewImageLoad = (recordId: string, img: HTMLImageElement) => {
    previewImgRef.current = img;
    if (paletteRecord.current === recordId) return;
    paletteRecord.current = recordId;
    const cached = paletteCacheRef.current.get(recordId);
    if (cached) {
      setImagePalette(cached);
      return;
    }
    const targetRecordId = recordId;
    if (paletteTimerRef.current !== null) window.clearTimeout(paletteTimerRef.current);
    paletteTimerRef.current = window.setTimeout(() => {
      paletteTimerRef.current = null;
      if (paletteRecord.current !== targetRecordId) return;
      const colors = extractImagePalette(img);
      if (paletteCacheRef.current.size >= 32) {
        const oldest = paletteCacheRef.current.keys().next().value;
        if (oldest !== undefined) paletteCacheRef.current.delete(oldest);
      }
      paletteCacheRef.current.set(targetRecordId, colors);
      setImagePalette(colors);
    }, 0);
  };
  const triggerCurrentImageEnlarge = (): Promise<boolean> => {
    if (!current) return Promise.resolve(false);
    if (isCurrentLocalSvg) return enlargeLocalSvgImage(previewImgRef.current, current.width, current.height);
    return enlargeRecordImage(current.id);
  };
  const renderImagePreviewContent = () => current ? <>
    <ImagePreview
      key={current.id}
      recordId={current.id}
      native={native}
      active={active}
      cacheBust={current.kind === 'files' ? current.files[0]?.mtimeMs : undefined}
      intrinsicWidth={current.width}
      intrinsicHeight={current.height}
      vector={isCurrentLocalSvg}
      t={t}
      enlargeLabel={t('clipboardImageEnlarge')}
      onEnlarge={enlargeInteractive && snapshot.capabilities.nativeChrome ? triggerCurrentImageEnlarge : undefined}
      onImageLoad={(img) => handlePreviewImageLoad(current.id, img)}
      onImageError={current.kind === 'files' ? () => setLocalImageFailed(true) : undefined}
    />
    <ClipboardImagePalette colors={imagePalette} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />
    {current.kind === 'image' && <ClipboardImageQrBar codes={qrCodes} canCopy={canCopyDerived} canOpen={native && snapshot.capabilities.clipboardOpenTarget} onCopy={copyDerivedText} onOpenUrl={openQrUrl} t={t} />}
    {current.files.length > 0 && <ClipboardFilesCard entries={current.files} canCopy={canCopyDerived} onCopy={copyDerivedText}
      onReveal={snapshot.capabilities.clipboardOpenTarget ? (index) => revealFile(index) : undefined}
      revealLabel={t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager')} t={t} />}
  </> : null;
  return <section ref={panel} tabIndex={-1} inert={Boolean(snapshot.window.recordsEditorOpen) || editing !== null || confirmDelete} className="history-panel clipboard-detail" data-translate-view={translateActive || undefined} data-switching={(!translateActive && (!current || loading)) || undefined} aria-label={t('clipboardDetailsRegion')} aria-busy={translateActive ? translateBusy || busy : loading} onMouseDownCapture={(event) => {
    const target = event.target;
    if (target instanceof Element
      && target.closest('button:not([aria-haspopup=dialog])')
      && !target.closest('.clipboard-editor-layer, .clipboard-delete-confirm, [role=dialog], [role=menu]')) {
      event.preventDefault();
      if (panel.current && document.activeElement !== panel.current) {
        panel.current.focus({ preventScroll: true });
      }
    }
  }}>
    {translateActive ? <ClipboardDetailTranslate
      t={t}
      snapshot={snapshot}
      command={command}
      native={native}
      active={translateActive}
      recordId={id ?? null}
      busy={busy}
      session={translationSession}
      onExitTranslate={exitDetailMode}
    /> : <>
      <ActivityBeam label={t('working')} active={active && (loading || busy || enlarging || linkPreviewLoading)} />
      <header className="clipboard-detail-toolbar" data-tauri-drag-region>
        {toolbarMode}
        {shown && <RecordActions detailMode recordId={shown.id} allowMarkedDelete t={t} native={native && current !== null && !loading} favorite={shown.isFavorite} pinned={shown.isPinned} deleteLabel={t('deleteClipboard')}
          onOpenTarget={openTargetAction}
          onCopy={showToolbarCopy ? () => (derivedActionText !== null ? copyDerivedText(derivedActionText, derivedCopySourceId) : false) : undefined}
          onPaste={showToolbarPaste ? () => (derivedActionText !== null && current ? pasteDerivedText(derivedActionText, current.id) : false) : undefined}
          onSpeak={showToolbarSpeak ? { speaking: isSpeakingDetail, label: t('speakText'), disabled: busy, onClick: toggleDetailSpeech } : undefined}
          translateActive={false}
          onTranslate={showToolbarTranslate ? () => { detailSpeech.stopSpeech(); return action('translate'); } : undefined}
          onNote={() => { if (current && !snapshot.window.recordsEditorOpen && editing === null) { setConfirmDelete(false); setEditing({ id: current.id }); } }} onUpdate={(type) => { if (type === 'delete') { requestDelete(); return false; } return action(type); }} busy={busy} retainDelete />}
      </header>
      <HistoryList scrollOnly active={active} scrollLabel={t('scrollClipboardDetailsAria')} list={list} pinnedList={pinned} pinned={[]} onNearEnd={() => {}}>
        {current ? <div className="clipboard-detail-content" key={current.id}>
          {current.kind === 'text'
            ? <>
              {activeLinkPreviewImage && <LinkPreviewCover
                key={activeLinkPreviewImage}
                src={activeLinkPreviewImage}
                alt={activeLinkPreviewTitle ?? ''}
                onError={() => setLinkPreviewImageFailed(true)}
              />}
              {textLocalImage && current.localImage && <>
                <ImagePreview
                  key={`${current.id}:${current.localImage.mtimeMs ?? ''}`}
                  recordId={current.id}
                  native={native}
                  active={active}
                  cacheBust={current.localImage.mtimeMs}
                  intrinsicWidth={current.width}
                  intrinsicHeight={current.height}
                  vector={isCurrentLocalSvg}
                  fallback={null}
                  t={t}
                  enlargeLabel={t('clipboardImageEnlarge')}
                  onEnlarge={enlargeInteractive && snapshot.capabilities.nativeChrome ? triggerCurrentImageEnlarge : undefined}
                  onImageLoad={(img) => handlePreviewImageLoad(current.id, img)}
                  onImageError={() => setLocalImageFailed(true)}
                />
                <ClipboardImagePalette colors={imagePalette} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />
              </>}
              {smart?.kind === 'imageData' && imageDataMode === 'preview'
                ? <ClipboardImageDataPreview
                  imageData={smart}
                  canEnlarge={enlargeInteractive && snapshot.capabilities.nativeChrome}
                  onEnlarge={(img) => enlargeSmartImage(smart, img)}
                  onDimensions={setImageDataDims}
                  t={t}
                />
                : isLinkRecord
                  ? <ClipboardUrlCard
                    source={<ClipboardTextPreview as="div" text={displayedText} recognized={displayedText === current.text ? recognizedText : undefined} className="clipboard-detail-text" data-tauri-drag-region="false" />}
                    url={smart?.kind === 'url' ? smart : null}
                    title={activeLinkPreviewTitle}
                    finalUrl={activeLinkPreviewFinalUrl}
                    canCopy={canCopyDerived}
                    onCopy={copyDerivedText}
                    t={t}
                  />
                  : <ClipboardTextPreview as="div" text={displayedText} recognized={displayedText === current.text ? recognizedText : undefined} className="clipboard-detail-text" data-tauri-drag-region="false" />}
              {smart?.kind === 'color' && <ClipboardColorCard color={smart} />}
              {smart?.kind === 'timestamp' && <ClipboardTimestampCard timestamp={smart} locale={language} t={t} />}
              {smart?.kind === 'datetime' && <ClipboardDateTimeCard dateTime={smart} locale={language} t={t} />}
              {smart?.kind === 'jwt' && <ClipboardJwtCard jwt={smart} locale={language} t={t} />}
              {smart?.kind === 'cron' && <ClipboardCronCard cron={smart} locale={language} t={t} />}
              {smart?.kind === 'math' && <ClipboardMathCard math={smart} t={t} />}
              {smart?.kind === 'number' && <ClipboardNumberCard number={smart} t={t} />}
              {smart?.kind === 'decoded' && <ClipboardDecodedCard decoded={smart} t={t} />}
            </>
            : showingImageText
              ? <div className="clipboard-detail-text" data-tauri-drag-region="false">{ocrText}</div>
              : singleImage
              ? renderImagePreviewContent()
              : <ClipboardFilesCard entries={current.files} canCopy={canCopyDerived} onCopy={copyDerivedText}
                onReveal={snapshot.capabilities.clipboardOpenTarget ? (index) => revealFile(index) : undefined}
                revealLabel={t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager')} t={t} />}
        </div> : failed ? <div className="history-empty" role="alert">{t(failed === 'unavailable' ? 'clipboardDetailUnavailable' : 'clipboardDetailLoadError')}{failed === 'retry' && <button type="button" onClick={() => { if (subFailed.current) setSubAttempt((value) => value + 1); setAttempt((value) => value + 1); }}>{t('retry')}</button>}</div> : null}
      </HistoryList>
      {current ? <footer className="clipboard-detail-metadata">
        <div><span>{t('clipboardDetailApplication')}</span><RecordHeading date={current.date} label={current.sourceApp?.name ?? 'Nami'} sourceApp={current.sourceApp} /></div>
        {detailTypeLabel !== null && <div data-meta="type"><span>{t('clipboardDetailType')}</span><span title={detailTypeLabel}>{detailTypeLabel}</span></div>}
        {current.kind === 'files' && current.files.length > 1 && <div data-meta="count"><span>{t('clipboardDetailCount')}</span><span>{current.files.length.toLocaleString('en')}</span></div>}
        {detailSizeLabel !== null && <div data-meta="size"><span>{t('clipboardDetailSize')}</span><span title={detailSizeLabel}>{detailSizeLabel}</span></div>}
        {((current.kind === 'text' && effectiveTextSubtype === null) || showingImageText) && <div data-meta="characters"><span>{t('clipboardDetailCharacters')}</span><span>{(current.kind === 'text' ? current.characterCount : ocrCharacterCount)?.toLocaleString('en')}</span></div>}
        {copiedTimeLabel !== null && <div data-meta="copied"><span>{t('clipboardDetailCopied')}</span><time dateTime={current.date}>{copiedTimeLabel}</time></div>}
      </footer> : loading && shown ? <footer className="clipboard-detail-metadata" aria-hidden="true" style={{ visibility: 'hidden' }}><div /><div /><div /><div /></footer> : null}
    </>}
    {editing && <ClipboardEditor recordId={editing.id} t={t} portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined} onClose={() => setEditing(null)} onSaved={(saved) => {
      if (saved.kind === 'text') translationSession.invalidateIfTextChanged(editing.id, saved.text);
      setDetail((value) => {
        if (!value || value.id !== editing.id) return value;
        const next = {
          ...value,
          title: saved.title,
          ...(saved.kind === 'text'
            ? {
              text: saved.text,
              characterCount: countUnicodeScalars(saved.text),
              textSubtype: classifyRecordTextSubtype(saved.text),
              ...(saved.text !== value.text ? { speechLanguage: undefined, localImage: null, width: null, height: null, size: null } : {}),
            }
            : {}),
        };
        cachePut(next);
        return next;
      });
    }} onReturnFocus={() => { returnFocusAction.current = 'note'; }} />}
    {confirmDelete && current && <ClipboardDeleteConfirm t={t} native={native} portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined} description={markedDeleteDescription(t, current)} onCancel={() => { returnFocusAction.current = 'delete'; setConfirmDelete(false); }} onConfirm={() => { setConfirmDelete(false); void action('delete'); }} />}
  </section>;
});
