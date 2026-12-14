import { clipboardOpenTarget, isClipboardFileMissingError, normalizeTextOpenTargetKind, type TextOpenTargetKind } from './openTarget';
import { lazy, memo, Suspense, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { ViewProps } from '../App';
import { RecordActions } from '../shared/RecordActions';
import { RecordHeading } from '../shared/RecordHeading';
import { ActivityBeam } from '../shared/ActivityBeam';
import { HistoryList, scrollViewportPage } from '../shared/HistoryList';
import { handleTablistKeyDown } from '../shared/tablist';
import { CLIPBOARD_BLOCKING_OVERLAY_SELECTOR, CLIPBOARD_DETAIL_ACTION_EVENT, dispatchClipboardDetailAction, type ClipboardDetailAction } from '../shared/clipboardRightKeys';
import { useClipboardEscape } from '../shared/clipboardEscape';
import { ClipboardDeleteConfirm, markedDeleteDescription } from './ClipboardDeleteConfirm';
import { BookmarkGroupDialog } from './BookmarkGroupDialog';
import { BookmarkPickerDialog } from './BookmarkPickerDialog';
import { ClipboardEditor } from './ClipboardEditor';
import { CLIPBOARD_FILE_STATUS_EVENT, dispatchLocalClipboardFeedback, dispatchLocalClipboardFileStatus, resolveCopyFeedbackKind, resolvePasteFeedbackKind, resolveUpdatedPinState, type ClipboardFeedbackKind, type ClipboardFileStatusDetail } from './clipboardFeedback';
import { bookmarkColorVar } from '../shared/bookmarks';
import { ImagePreview, isSingleImage, isSvgFilePath, type FileEntry } from './ClipboardMedia';
const LazyClipboardDetailTranslate = lazy(() => import('./ClipboardTranslatePane').then((module) => ({ default: module.ClipboardDetailTranslate })));
import { useClipboardTranslationSession } from './translationSession';
import {
  ClipboardColorCard,
  ClipboardCronCard,
  ClipboardDateTimeCard,
  ClipboardFilesCard,
  ClipboardIdCard,
  ClipboardImageDataPreview,
  ClipboardImagePalette,
  ClipboardImageQrBar,
  ClipboardIpCard,
  ClipboardJwtCard,
  ClipboardMathCard,
  ClipboardNumberCard,
  ClipboardTimestampCard,
  ClipboardUrlCard,
} from './ClipboardSmartDetail';
import { ClipboardCurlPreview } from './ClipboardCurlPreview';
import { ClipboardMarkdownPreview } from './ClipboardMarkdownPreview';
import { ClipboardTablePreview } from './ClipboardTablePreview';
import { ClipboardUrlParamsPreview } from './ClipboardUrlParamsPreview';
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
import { isTranslatableTextKind } from './contentRecognition';
import { countUnicodeScalars } from './previewText';
import { resolveEmailProviderLabel } from './emailIcons';
import { extractImagePalette, releaseImagePaletteCanvas } from './imagePalette';
import { prepareSmartImageForEnlarge, rasterizeVectorImageForEnlarge } from './imageDataExport';
import { analyzeDetailText, buildSmartImageDataSrc, formatLocalTimestamp, formatSmartJson, markdownToPlainText, parseCurlRequest, parseMarkdownBlocks, parseTableData, parseUrlQueryParams, resolveSmartDecoded, type SmartImageData } from './smartDetail';
import { resolveLanguage, type MessageKey, type Translate } from '../shared/i18n';
import { shouldConfirmRecordDelete } from '../shared/clipboardShortcuts';
import { isEffectiveLinkPreviewEnabled, isSmartViewEnabled, resolveSmartViews } from '../shared/smartViews';
import type { ClipboardResult } from '../shared/contracts';
import { classifyRecordTextSubtype, type ClipboardRecord, type ClipboardTextSubtype } from './useClipboard';
import './clipboard.css';

const FILE_TEXT_PREVIEW_ERROR_KEYS: Record<'empty' | 'missing' | 'unavailable', MessageKey> = {
  empty: 'clipboardFileContentEmpty',
  missing: 'clipboardFeedbackCopyFileMissing',
  unavailable: 'clipboardFileContentUnavailable',
};

export interface ClipboardDetailData extends ClipboardRecord {
  width: number | null;
  height: number | null;
  size: number | null;
  characterCount: number | null;
  files: FileEntry[];
  filesTotalCount?: number;
  hasExistingFile?: boolean;
  imageIndexStatus?: 'unindexed' | 'pending' | 'failed' | 'empty' | 'indexed';
  ocrText?: string;
  openTargetKind?: TextOpenTargetKind | null;
}

interface FileEntriesPagePayload {
  entries: FileEntry[];
  totalCount: number;
  hasMore: boolean;
}

const DETAIL_FILES_PAGE_SIZE = 80;

const QR_PREVIEW_DWELL_MS = 150;
const LINK_PREVIEW_STAGE2_TIMEOUT_MS = 12_000;
const FILE_IMAGE_OVERVIEW_HEIGHT = 240;
const RAPID_SWITCH_THRESHOLD_MS = 120;
const RAPID_IMAGE_LOAD_DELAY_MS = 70;
const MAX_PALETTE_CACHE_ENTRIES = 12;
const MAX_DETAIL_CACHE_ENTRIES = 6;
const MAX_DETAIL_CACHE_BYTES = 512 * 1024;
const MAX_FILE_TEXT_PREVIEW_CACHE_ENTRIES = 4;
const MAX_FILE_TEXT_PREVIEW_CACHE_BYTES = 256 * 1024;
const IMAGE_VIEW_TABS = ['image', 'text'] as const;
const IMAGE_DATA_VIEW_TABS = ['raw', 'preview'] as const;
const FILE_VIEW_TABS = ['file', 'content'] as const;
const JSON_VIEW_TABS = ['raw', 'pretty', 'minified'] as const;
const DECODED_VIEW_TABS = ['raw', 'decoded'] as const;
const MARKDOWN_VIEW_TABS = ['raw', 'preview'] as const;
const TABLE_VIEW_TABS = ['raw', 'table'] as const;
const CURL_VIEW_TABS = ['raw', 'request'] as const;
const URL_VIEW_TABS = ['raw', 'params'] as const;
const DECODED_TAB_LABEL_KEYS = {
  base64: 'clipboardDecodedBase64',
  url: 'clipboardDecodedUrl',
  html: 'clipboardDecodedHtml',
  escape: 'clipboardDecodedEscape',
} as const;

type ClipboardChangedPayload =
  | number
  | { revision?: number; immediate?: boolean; id?: string; recordId?: string }
  | null
  | undefined;

interface FileTextPreviewPayload {
  text: string;
  isCode: boolean;
  truncated: boolean;
}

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

function resolveDetailTypeLabel(
  record: ClipboardDetailData | null,
  subtype: ClipboardTextSubtype | null,
  emailDomain: string | null,
  t: Translate,
): string | null {
  if (!record) return null;
  if (record.kind === 'image') return t('clipboardImage');
  if (record.kind === 'files') return t((record.filesTotalCount ?? record.files.length) > 1 ? 'clipboardFiles' : 'clipboardFile');
  if (subtype === 'link') return t('clipboardFormatLink');
  if (subtype === 'email') return resolveEmailProviderLabel(emailDomain, t.locale) ?? t('clipboardFormatEmail');
  if (subtype === 'color') return t('clipboardFormatColor');
  return t('text');
}

function resolveDetailSizeLabel(
  record: ClipboardDetailData | null,
  hidden: boolean,
): string | null {
  if (hidden || !record || record.kind === 'text') return null;
  const dims = record.width != null && record.height != null
    ? `${record.width} × ${record.height}`
    : null;
  const bytes = record.size != null ? formatSize(record.size) : null;
  if (dims && bytes) return `${dims} · ${bytes}`;
  return dims ?? bytes;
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
      || x.textPreviewable !== y.textPreviewable
      || x.accessDenied !== y.accessDenied
      || x.mtimeMs !== y.mtimeMs
      || x.iconDataUrl !== y.iconDataUrl
    ) return false;
  }
  return true;
}

function sameDetail(a: ClipboardDetailData, b: ClipboardDetailData) {
  return a.id === b.id
    && a.kind === b.kind
    && a.title === b.title
    && a.text === b.text
    && a.date === b.date
    && a.isFavorite === b.isFavorite
    && a.bookmarkId === b.bookmarkId
    && a.isPinned === b.isPinned
    && a.ocrText === b.ocrText
    && a.imageIndexStatus === b.imageIndexStatus
    && a.openTargetKind === b.openTargetKind
    && a.characterCount === b.characterCount
    && a.size === b.size
    && a.width === b.width
    && a.height === b.height
    && a.sourceApp?.name === b.sourceApp?.name
    && a.sourceApp?.iconDataUrl === b.sourceApp?.iconDataUrl
    && a.filesTotalCount === b.filesTotalCount
    && a.hasExistingFile === b.hasExistingFile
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

export const ClipboardDetail = memo(function ClipboardDetail({ snapshot, native, t, command, cacheClearEpoch }: ViewProps & { cacheClearEpoch?: number }) {
  const id = snapshot.window.clipboardDetailId;
  const active = snapshot.window.clipboardVisible && snapshot.window.clipboardDetailVisible;
  const [detail, setDetail] = useState<ClipboardDetailData | null>(null);
  const [failed, setFailed] = useState<'unavailable' | 'retry' | null>(null);
  const [loading, setLoading] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [busy, setBusy] = useState(false);
  const [enlarging, setEnlarging] = useState(false);
  const [imageViewMode, setImageViewMode] = useState<'image' | 'text'>('image');
  const [imageOcr, setImageOcr] = useState<{ recordId: string; status: 'loading' | 'ready' | 'empty' | 'error'; text?: string } | null>(null);
  const [imageDataPreviewOpen, setImageDataPreviewOpen] = useState(false);
  const [imageDataPreviewState, setImageDataPreviewState] = useState<'loading' | 'ready' | 'error'>('loading');
  const [jsonViewMode, setJsonViewMode] = useState<'raw' | 'pretty' | 'minified'>('raw');
  const [decodedViewMode, setDecodedViewMode] = useState<'raw' | 'decoded'>('raw');
  const [markdownViewMode, setMarkdownViewMode] = useState<'raw' | 'preview'>('raw');
  const [tableViewMode, setTableViewMode] = useState<'raw' | 'table'>('raw');
  const [curlViewMode, setCurlViewMode] = useState<'raw' | 'request'>('raw');
  const [urlViewMode, setUrlViewMode] = useState<'raw' | 'params'>('raw');
  const [fileTextPreviewOpen, setFileTextPreviewOpen] = useState(false);
  const [fileTextPreview, setFileTextPreview] = useState<{ key: string; text: string; isCode: boolean; truncated: boolean } | null>(null);
  const [fileTextPreviewLoading, setFileTextPreviewLoading] = useState(false);
  const [fileTextPreviewError, setFileTextPreviewError] = useState<{ recordId: string; key: string; kind: 'empty' | 'missing' | 'unavailable' } | null>(null);
  const [extraFiles, setExtraFiles] = useState<{ recordId: string; entries: FileEntry[] } | null>(null);
  const [loadingMoreFiles, setLoadingMoreFiles] = useState(false);
  const [loadMoreFilesError, setLoadMoreFilesError] = useState(false);
  const [qrCodes, setQrCodes] = useState<string[]>([]);
  const [imagePalette, setImagePalette] = useState<string[]>([]);
  const [localImageFailed, setLocalImageFailed] = useState(false);
  const [openTargetKind, setOpenTargetKind] = useState<TextOpenTargetKind | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [pickingBookmark, setPickingBookmark] = useState(false);
  const [creatingBookmark, setCreatingBookmark] = useState(false);
  const [editing, setEditing] = useState<{ id: string } | null>(null);
  const [linkPreview, setLinkPreview] = useState<{ key: string; data: LinkPreviewData } | null>(null);
  const [linkPreviewLoading, setLinkPreviewLoading] = useState(false);
  const [linkPreviewImageFailed, setLinkPreviewImageFailed] = useState(false);
  const [linkPreviewCacheEpoch, setLinkPreviewCacheEpoch] = useState(0);
  const smartViews = useMemo(
    () => resolveSmartViews(snapshot.clipboardControls.smartViews),
    [snapshot.clipboardControls.smartViews],
  );
  const linkPreviewEnabled = isEffectiveLinkPreviewEnabled(snapshot.clipboardControls);
  const filePreviewEnabled = isSmartViewEnabled(smartViews, 'filePreview');
  const imageFilePreviewEnabled = isSmartViewEnabled(smartViews, 'imageFilePreview');
  const imagePaletteEnabled = isSmartViewEnabled(smartViews, 'imagePalette');
  const imageQrEnabled = isSmartViewEnabled(smartViews, 'imageQr');
  const showInvisibleCharacters = Boolean(snapshot.clipboardControls.showInvisibleCharacters);
  const operation = useRef(0);
  const processing = useRef(false);
  const enlargingRef = useRef(false);
  const paletteRecord = useRef<string | null>(null);
  const previewImgRef = useRef<HTMLImageElement | null>(null);
  const smartImagePreviewImgRef = useRef<HTMLImageElement | null>(null);
  const panel = useRef<HTMLElement>(null);
  const returnFocusAction = useRef<'note' | 'delete' | 'favorite' | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const pinned = useRef<HTMLDivElement>(null);
  const detailCacheRef = useRef(new Map<string, { record: ClipboardDetailData; bytes: number }>());
  const detailCacheBytesRef = useRef(0);
  const fileTextPreviewCacheRef = useRef(new Map<string, { text: string; isCode: boolean; truncated: boolean; bytes: number }>());
  const fileTextPreviewCacheBytesRef = useRef(0);
  const fileTextPreviewRequestRef = useRef(0);
  const fileTextPreviewLoadingRef = useRef(false);
  const filesPageRequestRef = useRef(0);
  const loadingMoreFilesRef = useRef(false);
  const detailRef = useRef<ClipboardDetailData | null>(detail);
  detailRef.current = detail;
  const imageOcrRequestRef = useRef(0);
  const paletteCacheRef = useRef(new Map<string, string[]>());
  const retainedActionsRef = useRef<{
    openTargetKind: TextOpenTargetKind | null;
    showTranslate: boolean;
  } | null>(null);
  const paletteTimerRef = useRef<number | null>(null);
  const prevDetailIdRef = useRef<string | null>(null);
  const lastDetailSwitchAtRef = useRef(0);
  const detailImageLoadDelayRef = useRef(0);
  if (!active || !id) {
    prevDetailIdRef.current = null;
    lastDetailSwitchAtRef.current = 0;
    detailImageLoadDelayRef.current = 0;
  } else if (prevDetailIdRef.current !== id) {
    const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
    const elapsed = prevDetailIdRef.current !== null ? now - lastDetailSwitchAtRef.current : Infinity;
    detailImageLoadDelayRef.current = elapsed < RAPID_SWITCH_THRESHOLD_MS ? RAPID_IMAGE_LOAD_DELAY_MS : 0;
    prevDetailIdRef.current = id;
    lastDetailSwitchAtRef.current = now;
  }
  const clearFileTextPreviewCache = () => {
    fileTextPreviewCacheRef.current.clear();
    fileTextPreviewCacheBytesRef.current = 0;
  };
  const deleteFileTextPreviewCacheForRecord = (recordId: string) => {
    const prefix = `${recordId}:`;
    for (const [key, entry] of fileTextPreviewCacheRef.current.entries()) {
      if (!key.startsWith(prefix)) continue;
      fileTextPreviewCacheRef.current.delete(key);
      fileTextPreviewCacheBytesRef.current = Math.max(0, fileTextPreviewCacheBytesRef.current - entry.bytes);
    }
  };
  const putFileTextPreviewCache = (key: string, text: string, isCode: boolean, truncated: boolean) => {
    const cache = fileTextPreviewCacheRef.current;
    const existing = cache.get(key);
    if (existing) {
      cache.delete(key);
      fileTextPreviewCacheBytesRef.current = Math.max(0, fileTextPreviewCacheBytesRef.current - existing.bytes);
    }
    const bytes = text.length * 2;
    if (bytes > MAX_FILE_TEXT_PREVIEW_CACHE_BYTES) return;
    cache.set(key, { text, isCode, truncated, bytes });
    fileTextPreviewCacheBytesRef.current += bytes;
    while (cache.size > MAX_FILE_TEXT_PREVIEW_CACHE_ENTRIES || fileTextPreviewCacheBytesRef.current > MAX_FILE_TEXT_PREVIEW_CACHE_BYTES) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      const removed = cache.get(oldest);
      cache.delete(oldest);
      if (removed) {
        fileTextPreviewCacheBytesRef.current = Math.max(0, fileTextPreviewCacheBytesRef.current - removed.bytes);
      }
    }
  };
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
  const invalidateRecordCaches = (recordId: string) => {
    deleteDetailCache(recordId);
    deleteFileTextPreviewCacheForRecord(recordId);
    setFileTextPreviewError((prev) => (prev?.recordId === recordId ? null : prev));
  };
  const clearAllDetailCaches = () => {
    clearDetailCache();
    clearFileTextPreviewCache();
    paletteCacheRef.current.clear();
    releaseImagePaletteCanvas();
    clearDetailLinkPreviewCache();
  };
  const resetFileTextPreviewState = () => {
    fileTextPreviewRequestRef.current += 1;
    fileTextPreviewLoadingRef.current = false;
    setFileTextPreviewOpen(false);
    setFileTextPreview(null);
    setFileTextPreviewLoading(false);
    setFileTextPreviewError(null);
  };
  const resetSmartTextViewModes = () => {
    setJsonViewMode('raw');
    setDecodedViewMode('raw');
    setMarkdownViewMode('raw');
    setTableViewMode('raw');
    setCurlViewMode('raw');
    setUrlViewMode('raw');
  };
  const resetDetailPreviewState = () => {
    setImageDataPreviewOpen(false);
    setImageDataPreviewState('loading');
    resetSmartTextViewModes();
    smartImagePreviewImgRef.current = null;
    resetFileTextPreviewState();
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
      clearAllDetailCaches();
      resetDetailPreviewState();
      setFileTextPreviewError(null);
      setLinkPreview(null);
      setLinkPreviewLoading(false);
      setLinkPreviewImageFailed(false);
    }
  }, [active, snapshot.window.recordsSession]);
  const lastExternalCacheClearEpochRef = useRef(cacheClearEpoch);
  useEffect(() => {
    if (cacheClearEpoch === undefined) return;
    if (lastExternalCacheClearEpochRef.current === cacheClearEpoch) return;
    lastExternalCacheClearEpochRef.current = cacheClearEpoch;
    clearAllDetailCaches();
    imageOcrRequestRef.current += 1;
    setImageOcr(null);
    setLinkPreview(null);
    setLinkPreviewLoading(false);
    setLinkPreviewImageFailed(false);
    setLinkPreviewCacheEpoch((value) => value + 1);
  }, [cacheClearEpoch]);
  useEffect(() => {
    if (!native || cacheClearEpoch !== undefined) return;
    let disposed = false;
    const subscription = listen('clipboard_cache_cleared', () => {
      if (disposed) return;
      clearAllDetailCaches();
      setLinkPreview(null);
      setLinkPreviewLoading(false);
      setLinkPreviewImageFailed(false);
      setLinkPreviewCacheEpoch((value) => value + 1);
    });
    return () => {
      disposed = true;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native, cacheClearEpoch]);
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
    if (editing !== null || confirmDelete || pickingBookmark || creatingBookmark || snapshot.window.recordsEditorOpen || !returnFocusAction.current) return;
    const actionType = returnFocusAction.current;
    returnFocusAction.current = null;
    const selector = actionType === 'note'
      ? '[data-action=note] button:not(:disabled)'
      : actionType === 'favorite'
        ? '[data-action=favorite] button:not(:disabled)'
        : '[data-action=delete] button:not(:disabled)';
    const target = panel.current?.querySelector<HTMLElement>(selector) ?? panel.current;
    target?.focus({ preventScroll: true });
  });
  const [subAttempt, setSubAttempt] = useState(0);
  const subFailed = useRef(false);
  const activeIdRef = useRef<string | null>(id);
  activeIdRef.current = id;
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
    const subscription = listen<ClipboardChangedPayload>('clipboard_changed', ({ payload }) => {
      if (disposed) return;
      const payloadObj = typeof payload === 'object' && payload !== null ? payload : null;
      const changedId = typeof payloadObj?.recordId === 'string'
        ? payloadObj.recordId
        : typeof payloadObj?.id === 'string'
          ? payloadObj.id
          : null;
      const immediate = Boolean(payloadObj?.immediate);
      const currentId = activeIdRef.current;
      if (changedId !== null) {
        invalidateRecordCaches(changedId);
        if (changedId === currentId) {
          void loadDetailRef.current?.(true);
        }
      } else if (immediate) {
        clearDetailCache();
        clearFileTextPreviewCache();
        setFileTextPreviewError(null);
        void loadDetailRef.current?.(true);
      } else if (currentId) {
        invalidateRecordCaches(currentId);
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
    if (!active) return;
    const onLocalFileStatus = (event: Event) => {
      const detail = (event as CustomEvent<ClipboardFileStatusDetail | undefined>).detail;
      if (!detail || detail.source === 'detail' || typeof detail.recordId !== 'string') return;
      invalidateRecordCaches(detail.recordId);
      if (detail.recordId === activeIdRef.current) {
        void loadDetailRef.current?.(true);
      }
    };
    window.addEventListener(CLIPBOARD_FILE_STATUS_EVENT, onLocalFileStatus);
    if (!native) {
      return () => window.removeEventListener(CLIPBOARD_FILE_STATUS_EVENT, onLocalFileStatus);
    }
    let disposed = false;
    const subscription = listen<unknown>('clipboard_file_status_changed', ({ payload }) => {
      if (disposed || typeof payload !== 'string' || !payload) return;
      invalidateRecordCaches(payload);
      if (payload === activeIdRef.current) {
        void loadDetailRef.current?.(true);
      }
    });
    return () => {
      disposed = true;
      window.removeEventListener(CLIPBOARD_FILE_STATUS_EVENT, onLocalFileStatus);
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [active, native]);
  useEffect(() => {
    ++operation.current; processing.current = false; enlargingRef.current = false; paletteRecord.current = null; previewImgRef.current = null;
    fileTextPreviewRequestRef.current += 1; fileTextPreviewLoadingRef.current = false;
    filesPageRequestRef.current += 1; loadingMoreFilesRef.current = false;
    imageOcrRequestRef.current += 1;
    if (paletteTimerRef.current !== null) { window.clearTimeout(paletteTimerRef.current); paletteTimerRef.current = null; }
    setBusy(false); setEnlarging(false); setFailed(null); setConfirmDelete(false); setPickingBookmark(false); setCreatingBookmark(false); setImageViewMode('image'); setImageOcr(null); setImageDataPreviewOpen(false); resetSmartTextViewModes(); setFileTextPreviewOpen(false); setFileTextPreview(null); setFileTextPreviewLoading(false); setFileTextPreviewError(null); setExtraFiles(null); setLoadingMoreFiles(false); setLoadMoreFilesError(false); setQrCodes([]); setOpenTargetKind(null); setLocalImageFailed(false);
    list.current?.scrollTo(0, 0);
    if (!active || !native || !id) { loadDetailRef.current = null; setDetail(null); setLoading(false); setImagePalette([]); return; }
    const cachedPalette = imagePaletteEnabled ? paletteCacheRef.current.get(id) : undefined;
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
          const prev = detailRef.current;
          if (!prev || prev.id !== value.id || !sameFileEntries(prev.files, value.files) || prev.filesTotalCount !== value.filesTotalCount) {
            filesPageRequestRef.current += 1;
            loadingMoreFilesRef.current = false;
            setExtraFiles(null);
            setLoadingMoreFiles(false);
            setLoadMoreFilesError(false);
          }
          setDetail((existing) => {
            if (existing && sameDetail(existing, value)) return existing;
            if (existing && (existing.kind !== value.kind || existing.size !== value.size)) {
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
  const localImageVersion = current?.kind === 'files' && current.files.length === 1
    ? `${current.files[0].path}:${current.files[0].mtimeMs ?? ''}:${current.files[0].previewable ?? ''}`
    : null;
  useEffect(() => {
    setLocalImageFailed(false);
    previewImgRef.current = null;
  }, [localImageVersion]);
  const prevImageFilePreviewEnabledRef = useRef(imageFilePreviewEnabled);
  useEffect(() => {
    if (prevImageFilePreviewEnabledRef.current === imageFilePreviewEnabled) return;
    prevImageFilePreviewEnabledRef.current = imageFilePreviewEnabled;
    clearDetailCache();
    if (!imageFilePreviewEnabled) {
      paletteCacheRef.current.clear();
      releaseImagePaletteCanvas();
    }
    if (active && current?.kind === 'files') {
      void loadDetailRef.current?.(true);
    }
  }, [imageFilePreviewEnabled, active, current?.kind]);
  const singleImage = shown?.kind === 'image' || (imageFilePreviewEnabled && shown?.kind === 'files' && isSingleImage(shown.files) && !localImageFailed);
  const { recognized: recognizedText, smart } = useMemo(
    () => (current?.kind === 'text' ? analyzeDetailText(current.text, smartViews) : { recognized: null, smart: null }),
    [current?.kind, current?.text, smartViews],
  );
  const effectiveTextSubtype: ClipboardTextSubtype | null = current?.kind === 'text'
    ? (recognizedText?.match.kind === 'link' || recognizedText?.match.kind === 'email' || recognizedText?.match.kind === 'color'
      ? recognizedText.match.kind
      : (current.textSubtype ?? null))
    : null;
  const isLinkRecord = current?.kind === 'text' && effectiveTextSubtype === 'link';
  const isHttpLinkRecord = isLinkRecord
    && (recognizedText?.match.kind === 'link' ? recognizedText.match.httpPreviewable : true);
  const canSwitchJsonView = Boolean(current?.kind === 'text' && smart?.kind === 'json');
  const activeJsonMode = canSwitchJsonView ? jsonViewMode : 'raw';
  const derivedJsonText = useMemo(
    () => (canSwitchJsonView && current && activeJsonMode !== 'raw'
      ? formatSmartJson(current.text, activeJsonMode)
      : null),
    [canSwitchJsonView, current?.text, activeJsonMode],
  );
  const canSwitchDecodedView = Boolean(current?.kind === 'text' && smart?.kind === 'decoded');
  const activeDecodedMode = canSwitchDecodedView ? decodedViewMode : 'raw';
  const showingDecodedView = canSwitchDecodedView && activeDecodedMode === 'decoded';
  const resolvedDecoded = useMemo(
    () => (showingDecodedView && current && smart?.kind === 'decoded'
      ? resolveSmartDecoded(current.text, smart.encoding)
      : null),
    [showingDecodedView, current?.text, smart],
  );
  const derivedDecodedText = resolvedDecoded ? (resolvedDecoded.jsonPretty ?? resolvedDecoded.text) : null;
  const canSwitchMarkdownView = Boolean(current?.kind === 'text' && smart?.kind === 'markdown');
  const activeMarkdownMode = canSwitchMarkdownView ? markdownViewMode : 'raw';
  const showingMarkdownPreview = canSwitchMarkdownView && activeMarkdownMode === 'preview';
  const markdownPreview = useMemo(() => {
    if (!showingMarkdownPreview || !current) return null;
    const blocks = parseMarkdownBlocks(current.text);
    return { blocks, plainText: markdownToPlainText(blocks) };
  }, [showingMarkdownPreview, current?.text]);
  const canSwitchTableView = Boolean(current?.kind === 'text' && smart?.kind === 'table');
  const activeTableMode = canSwitchTableView ? tableViewMode : 'raw';
  const showingTablePreview = canSwitchTableView && activeTableMode === 'table';
  const tablePreview = useMemo(() => {
    if (!showingTablePreview || !current || smart?.kind !== 'table') return null;
    return parseTableData(current.text, smart.format);
  }, [showingTablePreview, current?.text, smart]);
  const canSwitchCurlView = Boolean(current?.kind === 'text' && smart?.kind === 'curl');
  const activeCurlMode = canSwitchCurlView ? curlViewMode : 'raw';
  const showingCurlPreview = canSwitchCurlView && activeCurlMode === 'request';
  const curlPreview = useMemo(() => {
    if (!showingCurlPreview || !current) return null;
    return parseCurlRequest(current.text);
  }, [showingCurlPreview, current?.text]);
  const canSwitchUrlView = Boolean(current?.kind === 'text' && smart?.kind === 'url');
  const activeUrlMode = canSwitchUrlView ? urlViewMode : 'raw';
  const showingUrlParamsPreview = canSwitchUrlView && activeUrlMode === 'params';
  const urlParamsPreview = useMemo(() => {
    if (!showingUrlParamsPreview || !current) return null;
    return parseUrlQueryParams(current.text);
  }, [showingUrlParamsPreview, current?.text]);
  const displayedText = derivedJsonText ?? derivedDecodedText ?? current?.text ?? '';
  const displayedRecognizedText = showingDecodedView ? null : recognizedText;
  const canPreviewImageData = Boolean(current?.kind === 'text' && smart?.kind === 'imageData');
  const showingImageDataPreview = canPreviewImageData && imageDataPreviewOpen;
  const imageDataSrc = useMemo(
    () => (showingImageDataPreview && current ? buildSmartImageDataSrc(current.text) : null),
    [showingImageDataPreview, current?.text],
  );
  const singleTextFileKey = current?.kind === 'files'
    && !singleImage
    && current.files.length === 1
    && (current.files[0].exists || (fileTextPreviewOpen && fileTextPreviewError?.recordId === current.id))
    && !current.files[0].isDir
    && Boolean(current.files[0].textPreviewable)
    ? `${current.id}:${current.files[0].path}`
    : null;
  const canPreviewFileText = filePreviewEnabled && Boolean(singleTextFileKey);
  const activeFileTextPreview = singleTextFileKey && fileTextPreview?.key === singleTextFileKey ? fileTextPreview : null;
  const activeFileTextPreviewError = singleTextFileKey && fileTextPreviewError?.key === singleTextFileKey ? fileTextPreviewError.kind : null;
  const showingFileTextPreview = Boolean(canPreviewFileText && fileTextPreviewOpen && activeFileTextPreview !== null);
  const inFileContentMode = Boolean(canPreviewFileText && fileTextPreviewOpen && (showingFileTextPreview || fileTextPreviewLoading || activeFileTextPreviewError !== null));
  useEffect(() => {
    if (!canPreviewImageData) setImageDataPreviewOpen(false);
    if (!canPreviewFileText) resetFileTextPreviewState();
    if (!canSwitchJsonView) setJsonViewMode('raw');
    if (!canSwitchDecodedView) setDecodedViewMode('raw');
    if (!canSwitchMarkdownView) setMarkdownViewMode('raw');
    if (!canSwitchTableView) setTableViewMode('raw');
    if (!canSwitchCurlView) setCurlViewMode('raw');
    if (!canSwitchUrlView) setUrlViewMode('raw');
  }, [canPreviewImageData, canPreviewFileText, canSwitchJsonView, canSwitchDecodedView, canSwitchMarkdownView, canSwitchTableView, canSwitchCurlView, canSwitchUrlView]);
  useEffect(() => {
    if (!active || !native || !current || current.kind !== 'text' || !snapshot.capabilities.clipboardOpenTarget) { setOpenTargetKind(null); return; }
    if (current.openTargetKind !== undefined) {
      setOpenTargetKind(normalizeTextOpenTargetKind(current.openTargetKind));
      return;
    }
    let disposed = false;
    void clipboardOpenTarget(current.id, false)
      .then((kind) => { if (!disposed) setOpenTargetKind(normalizeTextOpenTargetKind(kind)); })
      .catch(() => { if (!disposed) setOpenTargetKind(null); });
    return () => { disposed = true; };
  }, [active, native, current?.id, current?.kind, current?.text, current?.openTargetKind, snapshot.capabilities.clipboardOpenTarget]);
  useEffect(() => {
    if (!singleImage || !imagePaletteEnabled) {
      if (paletteTimerRef.current !== null) {
        window.clearTimeout(paletteTimerRef.current);
        paletteTimerRef.current = null;
      }
      paletteRecord.current = null;
      setImagePalette([]);
    }
  }, [singleImage, imagePaletteEnabled]);
  useEffect(() => {
    if (!active || !native || !imageQrEnabled || !current || current.kind !== 'image' || !snapshot.capabilities.imageOcr) { setQrCodes([]); return; }
    let disposed = false;
    const timer = window.setTimeout(() => {
      void invoke<string[]>('clipboard_image_qr_codes', { recordId: current.id })
        .then((codes) => { if (!disposed) setQrCodes(Array.isArray(codes) ? codes : []); })
        .catch(() => { if (!disposed) setQrCodes([]); });
    }, QR_PREVIEW_DWELL_MS);
    return () => { disposed = true; window.clearTimeout(timer); };
  }, [active, native, imageQrEnabled, current?.id, current?.kind, snapshot.capabilities.imageOcr, snapshot.window.recordsSession]);
  function handleFileMissing(recordId: string) {
    invalidateRecordCaches(recordId);
    dispatchLocalClipboardFileStatus(recordId, 'detail');
    if (activeIdRef.current === recordId) {
      void loadDetailRef.current?.(true);
    }
  }
  async function executeOpenTarget(fileIndex?: number): Promise<boolean> {
    if (!current || loading) return false;
    const revision = operation.current;
    const targetRecordId = current.id;
    try {
      await clipboardOpenTarget(targetRecordId, true, fileIndex);
      emitPortableFeedback('opened');
      return operation.current === revision;
    } catch (error) {
      if (isClipboardFileMissingError(error)) {
        handleFileMissing(targetRecordId);
        emitPortableFeedback('copyFileMissing');
      } else {
        emitPortableFeedback('actionFailed');
      }
      return false;
    }
  }
  function openCurrentTarget(): Promise<boolean> {
    return executeOpenTarget();
  }
  async function copyDerivedText(text: string, sourceRecordId?: string, feedbackKind?: ClipboardFeedbackKind) {
    if (!native || !current || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    try {
      await invoke('clipboard_text_copy', sourceRecordId ? { text, sourceRecordId } : { text });
      if (feedbackKind) emitDetailFeedback(feedbackKind);
      return operation.current === revision;
    } catch {
      emitDetailFeedback('copyFailed');
      return false;
    }
  }
  function emitPortableFeedback(kind: ClipboardFeedbackKind) {
    if (!snapshot.capabilities.nativeHistory) dispatchLocalClipboardFeedback(kind);
  }
  function emitDetailFeedback(kind: ClipboardFeedbackKind) {
    if (!snapshot.capabilities.nativeHistory) {
      dispatchLocalClipboardFeedback(kind);
    } else if (native) {
      void invoke('clipboard_feedback_emit', { kind }).catch(() => {});
    }
  }
  async function copyCurrentRecord(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    const recordId = current.id;
    try {
      const result = await invoke<ClipboardResult>('clipboard_record_copy', { recordId });
      const feedbackKind = resolveCopyFeedbackKind(result);
      if (feedbackKind === 'copyFileMissing') handleFileMissing(recordId);
      if (feedbackKind) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.copyStatus === 'current';
    } catch {
      emitPortableFeedback('copyFailed');
      return false;
    }
  }
  async function pasteCurrentRecord(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.autoPaste || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    const recordId = current.id;
    try {
      const result = await invoke<ClipboardResult>('clipboard_record_use', { recordId, action: 'paste' });
      if (result.code === 'clipboard_file_missing') handleFileMissing(recordId);
      const feedbackKind = resolvePasteFeedbackKind(result, Boolean(snapshot.window.clipboardPinned));
      if (feedbackKind) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      emitPortableFeedback('pasteFailed');
      return false;
    }
  }
  async function pasteDerivedText(
    text: string,
    sourceRecordId?: string,
    successFeedbackKind: ClipboardFeedbackKind = 'pasted',
  ): Promise<boolean> {
    if (!native || !current || !snapshot.capabilities.autoPaste || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    try {
      const result = await invoke<ClipboardResult>('clipboard_text_paste', sourceRecordId ? { text, sourceRecordId } : { text });
      const feedbackKind = resolvePasteFeedbackKind(result, Boolean(snapshot.window.clipboardPinned), successFeedbackKind);
      if (feedbackKind) {
        if (snapshot.capabilities.nativeHistory && result.status === 'dispatched' && successFeedbackKind !== 'pasted') {
          emitDetailFeedback(successFeedbackKind);
        } else {
          emitPortableFeedback(feedbackKind);
        }
      }
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      emitPortableFeedback('pasteFailed');
      return false;
    }
  }
  async function copyFileContent(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    const recordId = current.id;
    try {
      const result = await invoke<ClipboardResult>('clipboard_file_text_copy', { recordId });
      const feedbackKind = resolveCopyFeedbackKind(result, 'copiedFileContent');
      if (feedbackKind === 'copyFileMissing') handleFileMissing(recordId);
      if (feedbackKind) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.copyStatus === 'current';
    } catch {
      emitPortableFeedback('copyFailed');
      return false;
    }
  }
  async function pasteFileContent(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.autoPaste || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    const recordId = current.id;
    try {
      const result = await invoke<ClipboardResult>('clipboard_file_text_paste', { recordId });
      if (result.code === 'clipboard_file_missing') handleFileMissing(recordId);
      const feedbackKind = resolvePasteFeedbackKind(result, Boolean(snapshot.window.clipboardPinned), 'pastedFileContent');
      if (feedbackKind) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      emitPortableFeedback('pasteFailed');
      return false;
    }
  }
  async function copyPreviewImage(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.clipboardWrite || !smart || smart.kind !== 'imageData' || !imageDataSrc) return false;
    const revision = operation.current;
    try {
      const prepared = await prepareSmartImageForEnlarge(smart, imageDataSrc, smartImagePreviewImgRef.current);
      if (operation.current !== revision) return false;
      const result = await invoke<ClipboardResult>('clipboard_data_image_copy', { imageBase64: prepared.imageBase64 });
      const feedbackKind = resolveCopyFeedbackKind(result, 'copiedPreviewImage');
      if (feedbackKind) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.copyStatus === 'current';
    } catch {
      emitDetailFeedback('previewUnavailable');
      return false;
    }
  }
  async function pastePreviewImage(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.autoPaste || !snapshot.capabilities.clipboardWrite || !smart || smart.kind !== 'imageData' || !imageDataSrc) return false;
    const revision = operation.current;
    const recordId = current.id;
    try {
      const prepared = await prepareSmartImageForEnlarge(smart, imageDataSrc, smartImagePreviewImgRef.current);
      if (operation.current !== revision) return false;
      const result = await invoke<ClipboardResult>('clipboard_data_image_paste', {
        imageBase64: prepared.imageBase64,
        sourceRecordId: recordId,
      });
      const feedbackKind = resolvePasteFeedbackKind(result, Boolean(snapshot.window.clipboardPinned), 'pastedPreviewImage');
      if (feedbackKind) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      emitDetailFeedback('previewUnavailable');
      return false;
    }
  }
  async function openQrUrl(url: string): Promise<boolean> {
    if (!native || !snapshot.capabilities.clipboardOpenTarget) return false;
    const revision = operation.current;
    try {
      await invoke('clipboard_open_url', { url });
      emitPortableFeedback('opened');
      return operation.current === revision;
    } catch {
      emitPortableFeedback('actionFailed');
      return false;
    }
  }
  async function runEnlarge(task: (revision: number) => Promise<void>): Promise<boolean> {
    if (!native || !current || loading || enlargingRef.current || !snapshot.capabilities.nativeChrome) return false;
    const revision = operation.current;
    const targetRecordId = current.id;
    enlargingRef.current = true;
    setEnlarging(true);
    try {
      await task(revision);
      return operation.current === revision;
    } catch (error) {
      if (operation.current === revision) {
        if (isClipboardFileMissingError(error)) {
          handleFileMissing(targetRecordId);
          emitDetailFeedback('copyFileMissing');
        } else {
          emitDetailFeedback('previewUnavailable');
        }
      }
      return false;
    } finally {
      if (operation.current === revision) {
        enlargingRef.current = false;
        setEnlarging(false);
      }
    }
  }
  async function enlargeRecordImage(recordId: string): Promise<boolean> {
    return runEnlarge(() => invoke('clipboard_image_enlarge', { recordId }));
  }
  async function enlargeLocalSvgImage(img: HTMLImageElement | null, width?: number | null, height?: number | null): Promise<boolean> {
    if (!img) return false;
    return runEnlarge(async (revision) => {
      const prepared = rasterizeVectorImageForEnlarge(img, width, height);
      if (operation.current !== revision) return;
      await invoke('clipboard_data_image_enlarge', {
        imageBase64: prepared.imageBase64,
        naturalWidth: prepared.naturalWidth ?? null,
        naturalHeight: prepared.naturalHeight ?? null,
        vector: true,
      });
    });
  }
  async function enlargeSmartImage(imageData: SmartImageData, src: string, img: HTMLImageElement | null): Promise<boolean> {
    return runEnlarge(async (revision) => {
      const prepared = await prepareSmartImageForEnlarge(imageData, src, img);
      if (operation.current !== revision) return;
      await invoke('clipboard_data_image_enlarge', {
        imageBase64: prepared.imageBase64,
        naturalWidth: prepared.naturalWidth ?? null,
        naturalHeight: prepared.naturalHeight ?? null,
        vector: prepared.vector,
      });
    });
  }
  function openFile(index: number): Promise<boolean> {
    return executeOpenTarget(index);
  }
  async function action(type: 'translate' | 'favorite' | 'pin' | 'delete'): Promise<boolean> {
    const process = type === 'translate';
    if (!current || loading || processing.current && (process || type === 'delete')) return false;
    const revision = operation.current;
    const targetRecordId = current.id;
    const wasPinned = current.isPinned;
    const wasFavorite = Boolean(current.bookmarkId);
    if (process) { processing.current = true; setBusy(true); }
    try {
      if (process) await invoke('clipboard_record_process', { recordId: targetRecordId, action: type });
      else {
        const updateResult = await invoke<{ isPinned?: boolean } | void>('clipboard_record_update', { recordId: targetRecordId, action: type });
        if (type === 'delete') {
          invalidateRecordCaches(targetRecordId);
          emitPortableFeedback('deleted');
        } else if (type === 'pin') {
          const nextPinned = resolveUpdatedPinState(updateResult, !wasPinned);
          emitPortableFeedback(nextPinned ? 'pinned' : 'unpinned');
        } else if (type === 'favorite') {
          emitPortableFeedback(wasFavorite ? 'unbookmarked' : 'bookmarked');
        }
      }
      return operation.current === revision;
    } catch {
      if (!process) emitPortableFeedback('actionFailed');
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
    const bookmarkMarked = Boolean(current.bookmarkId && snapshot.bookmarkGroups.some((group) => group.id === current.bookmarkId));
    if (shouldConfirmRecordDelete(snapshot.clipboardControls.deleteConfirmPolicy, current.isPinned, bookmarkMarked)) setConfirmDelete(true);
    else void action('delete');
  }
  async function setRecordBookmark(targetBookmarkId: string | null): Promise<boolean> {
    if (!current || loading) return false;
    const revision = operation.current;
    const targetRecordId = current.id;
    try {
      await invoke('clipboard_record_update', { recordId: targetRecordId, action: 'bookmark', bookmarkId: targetBookmarkId });
      emitPortableFeedback(targetBookmarkId ? 'bookmarked' : 'unbookmarked');
      return operation.current === revision;
    } catch {
      emitPortableFeedback('actionFailed');
      return false;
    }
  }
  function triggerBookmark(): Promise<boolean> | boolean {
    const groups = snapshot.bookmarkGroups;
    if (!current || loading) return false;
    if (groups.length === 0) {
      setConfirmDelete(false);
      setPickingBookmark(false);
      setCreatingBookmark(true);
      return false;
    }
    if (groups.length === 1) {
      const only = groups[0];
      return setRecordBookmark(current.bookmarkId === only.id ? null : only.id);
    }
    setConfirmDelete(false);
    setCreatingBookmark(false);
    setPickingBookmark(true);
    return false;
  }
  const localModalOpen = editing !== null || confirmDelete || pickingBookmark || creatingBookmark;
  const detailActionBlocked = localModalOpen || Boolean(snapshot.window.recordsEditorOpen);
  const scrollDetail = useEffectEvent((direction: 'pageUp' | 'pageDown') => {
    const scroller = panel.current?.querySelector<HTMLElement>('.history-list');
    scrollViewportPage(scroller, direction);
  });
  const handleDetailAction = useEffectEvent((event: Event) => {
    if (!active) return;
    const actionType = (event as CustomEvent<ClipboardDetailAction>).detail;
    if (actionType === 'pageUp' || actionType === 'pageDown') {
      event.preventDefault();
      if (detailActionBlocked) return;
      if (!translateActive && (!current || loading)) return;
      scrollDetail(actionType);
      return;
    }
    if (translateActive && (actionType === 'copy' || actionType === 'paste' || actionType === 'derivedCopy' || actionType === 'derivedPaste' || actionType === 'cycleView')) return;
    if ((actionType === 'derivedCopy' || actionType === 'derivedPaste') && activeDetailView === 'default') return;
    if (actionType === 'paste' && activeDetailView === 'default') return;
    if (actionType !== 'note'
      && actionType !== 'delete'
      && actionType !== 'favorite'
      && actionType !== 'copy'
      && actionType !== 'paste'
      && actionType !== 'derivedCopy'
      && actionType !== 'derivedPaste'
      && actionType !== 'cycleView') return;
    event.preventDefault();
    if (!current || loading || detailActionBlocked) return;
    if (actionType === 'cycleView') {
      if (showImageModeSwitch) {
        selectImageViewMode(inImageTextMode ? 'image' : 'text');
      } else if (canPreviewImageData) {
        selectImageDataViewMode(showingImageDataPreview ? 'raw' : 'preview');
      } else if (canPreviewFileText) {
        selectFileViewMode(inFileContentMode ? 'file' : 'content');
      } else if (canSwitchJsonView) {
        const nextIdx = (JSON_VIEW_TABS.indexOf(activeJsonMode) + 1) % JSON_VIEW_TABS.length;
        setJsonViewMode(JSON_VIEW_TABS[nextIdx]);
      } else if (canSwitchDecodedView) {
        setDecodedViewMode(showingDecodedView ? 'raw' : 'decoded');
      } else if (canSwitchMarkdownView) {
        setMarkdownViewMode(showingMarkdownPreview ? 'raw' : 'preview');
      } else if (canSwitchTableView) {
        setTableViewMode(showingTablePreview ? 'raw' : 'table');
      } else if (canSwitchCurlView) {
        setCurlViewMode(showingCurlPreview ? 'raw' : 'request');
      } else if (canSwitchUrlView) {
        setUrlViewMode(showingUrlParamsPreview ? 'raw' : 'params');
      }
      return;
    }
    if (actionType === 'copy' || actionType === 'derivedCopy' || actionType === 'paste' || actionType === 'derivedPaste') {
      const kind = actionType === 'copy' || actionType === 'derivedCopy' ? 'copy' : 'paste';
      const btn = panel.current?.querySelector<HTMLButtonElement>(`[data-action=${kind}] button:not(:disabled)`);
      if (btn) {
        btn.click();
      } else if (activeDetailView === 'ocr') {
        emitDetailFeedback(kind === 'copy' ? 'copyNoText' : 'pasteNoText');
      } else if (activeDetailView === 'imageDataPreview') {
        emitDetailFeedback('previewUnavailable');
      } else if (activeDetailView === 'fileContent') {
        emitDetailFeedback(kind === 'copy' ? 'copyFailed' : 'pasteFailed');
      }
    } else if (actionType === 'note') {
      setConfirmDelete(false);
      setEditing({ id: current.id });
    } else if (actionType === 'favorite') {
      void triggerBookmark();
    } else {
      if (processing.current) return;
      requestDelete();
    }
  });
  const handleExternalDetailAction = useEffectEvent((actionType: 'copy' | 'paste') => {
    if (dispatchClipboardDetailAction(actionType)) return;
    if (!translateActive && activeDetailView === 'default') {
      panel.current?.querySelector<HTMLButtonElement>(`[data-action=${actionType}] button:not(:disabled)`)?.click();
    }
  });
  useEffect(() => {
    if (!active) return;
    const listener = (event: Event) => handleDetailAction(event);
    window.addEventListener(CLIPBOARD_DETAIL_ACTION_EVENT, listener);
    return () => window.removeEventListener(CLIPBOARD_DETAIL_ACTION_EVENT, listener);
  }, [active]);
  useEffect(() => {
    if (!active || !native) return;
    let disposed = false;
    const cycleSub = listen<unknown>('clipboard_detail_view_cycle', () => {
      if (disposed) return;
      dispatchClipboardDetailAction('cycleView');
    });
    const actionSub = listen<unknown>('clipboard_detail_action', ({ payload }) => {
      if (disposed) return;
      if (payload === 'pageUp' || payload === 'pageDown') {
        dispatchClipboardDetailAction(payload);
        return;
      }
      if (payload !== 'copy' && payload !== 'paste') return;
      handleExternalDetailAction(payload);
    });
    return () => {
      disposed = true;
      void cycleSub.then((unlisten) => unlisten()).catch(() => {});
      void actionSub.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [active, native]);
  const handleNativeDetailWindowKey = useEffectEvent((event: KeyboardEvent) => {
    if (!active || !snapshot.capabilities.nativeHistory || event.defaultPrevented) return;
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.isComposing || event.keyCode === 229) return;
    if (event.key !== 'PageDown' && event.key !== 'PageUp') return;
    if (detailActionBlocked) return;
    if (document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR)) return;
    const target = event.target;
    const fromPage = target === document.body || target === document.documentElement || target === document || target === window;
    if (!fromPage) return;
    if (!translateActive && (!current || loading)) return;
    event.preventDefault();
    scrollDetail(event.key === 'PageDown' ? 'pageDown' : 'pageUp');
  });
  useEffect(() => {
    if (!active || !snapshot.capabilities.nativeHistory) return;
    window.addEventListener('keydown', handleNativeDetailWindowKey);
    return () => window.removeEventListener('keydown', handleNativeDetailWindowKey);
  }, [active, snapshot.capabilities.nativeHistory]);
  useClipboardEscape({
    active,
    windowState: snapshot.window,
    command,
    localModalOpen,
  });
  const canCopyDerived = native && current !== null && snapshot.capabilities.clipboardWrite;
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
    translationFailed: t('translationFailed'),
  });
  const translateBusy = Boolean(
    translateActive
      && (translationSession.entry?.slots.some((slot) => slot.pending)
        || translationSession.entry?.retryingSlots.some(Boolean)),
  );
  const activeImageOcr = current && imageOcr?.recordId === current.id ? imageOcr : null;
  const ocrText = current?.kind === 'image'
    ? (current.ocrText?.trim()
      ? current.ocrText
      : activeImageOcr?.status === 'ready'
        ? (activeImageOcr.text ?? '')
        : '')
    : '';
  const hasOcrText = Boolean(ocrText.trim());
  const showImageModeSwitch = Boolean(current?.kind === 'image' && snapshot.capabilities.imageOcr);
  const inImageTextMode = Boolean(showImageModeSwitch && imageViewMode === 'text');
  const showingImageText = Boolean(inImageTextMode && hasOcrText);
  const imageOcrLoading = Boolean(inImageTextMode && !hasOcrText && activeImageOcr?.status === 'loading');
  const imageOcrError = Boolean(inImageTextMode && !hasOcrText && activeImageOcr?.status === 'error');
  const imageOcrEmpty = Boolean(
    inImageTextMode
    && !hasOcrText
    && !imageOcrLoading
    && !imageOcrError
    && (current?.imageIndexStatus === 'empty' || activeImageOcr?.status === 'empty' || !native),
  );
  const requestImageOcr = (recordId: string) => {
    if (!native || !snapshot.capabilities.imageOcr) return;
    const req = ++imageOcrRequestRef.current;
    const op = operation.current;
    setImageOcr({ recordId, status: 'loading' });
    void invoke<string>('clipboard_image_text_extract', { recordId })
      .then((extracted) => {
        if (req !== imageOcrRequestRef.current || op !== operation.current) return;
        const text = typeof extracted === 'string' ? extracted : '';
        if (text.trim()) {
          setImageOcr({ recordId, status: 'ready', text });
        } else {
          setImageOcr({ recordId, status: 'empty' });
        }
      })
      .catch(() => {
        if (req !== imageOcrRequestRef.current || op !== operation.current) return;
        setImageOcr({ recordId, status: 'error' });
      });
  };
  const selectImageViewMode = (nextMode: 'image' | 'text') => {
    setImageViewMode(nextMode);
    if (nextMode !== 'text' || !current || current.kind !== 'image' || !snapshot.capabilities.imageOcr) return;
    if (current.ocrText?.trim() || current.imageIndexStatus === 'empty') return;
    if (activeImageOcr && (activeImageOcr.status === 'loading' || activeImageOcr.status === 'ready' || activeImageOcr.status === 'empty')) return;
    if (native) requestImageOcr(current.id);
  };
  const canTranslate = current?.kind === 'text'
    ? Boolean(current.text.trim())
      && effectiveTextSubtype === null
      && isTranslatableTextKind(recognizedText?.match.kind)
    : showingImageText;
  useEffect(() => {
    if (current?.kind === 'text') translationSession.invalidateIfTextChanged(current.id, current.text);
  }, [current?.id, current?.kind, current?.text, translationSession.invalidateIfTextChanged]);
  useEffect(() => {
    if (translateActive) resetDetailPreviewState();
  }, [translateActive]);
  useEffect(() => { list.current?.scrollTo(0, 0); }, [showingImageText, showingImageDataPreview, showingFileTextPreview, activeJsonMode, activeDecodedMode, activeMarkdownMode, activeTableMode, activeCurlMode, activeUrlMode]);
  const enlargeInteractive = native && current !== null && !loading;
  const language = resolveLanguage(snapshot.locale);
  const displayedFiles = useMemo(
    () => {
      if (!current) return [];
      if (extraFiles?.recordId === current.id && extraFiles.entries.length > 0) {
        return [...current.files, ...extraFiles.entries];
      }
      return current.files;
    },
    [current, extraFiles],
  );
  const totalFilesCount = current ? Math.max(displayedFiles.length, current.filesTotalCount ?? current.files.length) : 0;
  const hasMoreFiles = Boolean(current && displayedFiles.length < totalFilesCount);
  const loadMoreFiles = async () => {
    if (!native || !current || !hasMoreFiles || loadingMoreFilesRef.current) return;
    const targetId = current.id;
    const offset = displayedFiles.length;
    const requestToken = ++filesPageRequestRef.current;
    const revision = operation.current;
    loadingMoreFilesRef.current = true;
    setLoadingMoreFiles(true);
    setLoadMoreFilesError(false);
    try {
      const page = await invoke<FileEntriesPagePayload>('clipboard_record_files_page', {
        recordId: targetId,
        offset,
        limit: DETAIL_FILES_PAGE_SIZE,
      });
      if (filesPageRequestRef.current !== requestToken || operation.current !== revision || activeIdRef.current !== targetId) return;
      if (page.entries.length > 0) {
        setExtraFiles((prev) => {
          const base = prev?.recordId === targetId ? prev.entries : [];
          if (current.files.length + base.length !== offset) return prev;
          return { recordId: targetId, entries: [...base, ...page.entries] };
        });
      }
    } catch {
      if (filesPageRequestRef.current === requestToken && operation.current === revision && activeIdRef.current === targetId) {
        setLoadMoreFilesError(true);
      }
    } finally {
      if (filesPageRequestRef.current === requestToken) {
        loadingMoreFilesRef.current = false;
        setLoadingMoreFiles(false);
      }
    }
  };
  let effectiveOpenTarget: TextOpenTargetKind | null = null;
  if (snapshot.capabilities.clipboardOpenTarget && current) {
    if (current.kind === 'text') {
      effectiveOpenTarget = current.openTargetKind !== undefined
        ? normalizeTextOpenTargetKind(current.openTargetKind)
        : openTargetKind;
    } else if (current.hasExistingFile ?? displayedFiles.some((entry) => entry.exists)) {
      effectiveOpenTarget = 'file';
    }
  }
  // View model rule:
  // - Top segmented tabs: 1:1 whole-content view transforms (Tab cycles; ⌘C / Enter act WYSIWYG on active tab).
  // - Inline smart cards: 1:N structured property / conversion panels (original text stays above; card buttons copy fields).
  let activeDetailView: 'default' | 'ocr' | 'fileContent' | 'imageDataPreview' | 'jsonPretty' | 'jsonMinified' | 'decoded' | 'markdownPreview' = 'default';
  if (inImageTextMode) activeDetailView = 'ocr';
  else if (inFileContentMode) activeDetailView = 'fileContent';
  else if (showingImageDataPreview) activeDetailView = 'imageDataPreview';
  else if (canSwitchJsonView && activeJsonMode === 'pretty') activeDetailView = 'jsonPretty';
  else if (canSwitchJsonView && activeJsonMode === 'minified') activeDetailView = 'jsonMinified';
  else if (showingDecodedView) activeDetailView = 'decoded';
  else if (showingMarkdownPreview) activeDetailView = 'markdownPreview';
  const derivedViewActive = active && !translateActive && activeDetailView !== 'default';
  const lastSyncedDerivedRef = useRef(false);
  useEffect(() => {
    if (!native || !snapshot.capabilities.nativeHistory) {
      lastSyncedDerivedRef.current = derivedViewActive;
      return;
    }
    if (lastSyncedDerivedRef.current === derivedViewActive) return;
    lastSyncedDerivedRef.current = derivedViewActive;
    void invoke('clipboard_detail_derived_set', { active: derivedViewActive }).catch(() => {});
  }, [native, snapshot.capabilities.nativeHistory, derivedViewActive]);
  const switchingCold = Boolean((loading || (active && id !== null && !failed)) && !current && shown !== null && !translateActive);
  if (!active || translateActive || failed || !shown) {
    retainedActionsRef.current = null;
  } else if (current && !loading) {
    retainedActionsRef.current = {
      openTargetKind: effectiveOpenTarget,
      showTranslate: Boolean(canTranslate),
    };
  }
  const retainedActions = switchingCold ? retainedActionsRef.current : null;
  const toolbarOpenTargetKind = switchingCold ? (retainedActions?.openTargetKind ?? null) : effectiveOpenTarget;
  const openTargetAction = shown && toolbarOpenTargetKind ? {
    kind: toolbarOpenTargetKind,
    label: toolbarOpenTargetKind === 'file'
      ? t('clipboardOpenFile')
      : toolbarOpenTargetKind === 'link'
        ? t('clipboardQrOpenLink')
        : t('clipboardOpenEmail'),
    onClick: () => openCurrentTarget(),
  } : undefined;
  const selectImageDataViewMode = (nextMode: 'raw' | 'preview') => {
    if (!canPreviewImageData) return;
    setImageDataPreviewOpen(nextMode === 'preview');
  };
  const selectFileViewMode = (nextMode: 'file' | 'content') => {
    if (!canPreviewFileText || !current || !singleTextFileKey) return;
    if (nextMode === 'file') {
      resetFileTextPreviewState();
      return;
    }
    if (showingFileTextPreview || fileTextPreviewLoadingRef.current) return;
    const cacheKey = `${singleTextFileKey}:${current.files[0].mtimeMs ?? ''}:${current.size ?? ''}`;
    const cached = fileTextPreviewCacheRef.current.get(cacheKey);
    if (cached) {
      setFileTextPreviewError(null);
      setFileTextPreview({ key: singleTextFileKey, text: cached.text, isCode: cached.isCode, truncated: cached.truncated });
      setFileTextPreviewOpen(true);
      return;
    }
    const req = ++fileTextPreviewRequestRef.current;
    const op = operation.current;
    const targetRecordId = current.id;
    const targetKey = singleTextFileKey;
    fileTextPreviewLoadingRef.current = true;
    setFileTextPreviewError(null);
    setFileTextPreviewOpen(true);
    setFileTextPreviewLoading(true);
    void invoke<FileTextPreviewPayload>('clipboard_file_text_preview', { recordId: targetRecordId })
      .then((result) => {
        if (req !== fileTextPreviewRequestRef.current || op !== operation.current) return;
        const text = typeof result?.text === 'string' ? result.text : '';
        if (!text) {
          setFileTextPreviewError({ recordId: targetRecordId, key: targetKey, kind: 'empty' });
          setFileTextPreviewOpen(true);
          return;
        }
        const isCode = Boolean(result.isCode);
        const truncated = Boolean(result.truncated);
        putFileTextPreviewCache(cacheKey, text, isCode, truncated);
        setFileTextPreview({ key: targetKey, text, isCode, truncated });
        setFileTextPreviewOpen(true);
      })
      .catch((error) => {
        if (req !== fileTextPreviewRequestRef.current || op !== operation.current) return;
        if (isClipboardFileMissingError(error)) {
          handleFileMissing(targetRecordId);
          setFileTextPreviewError({ recordId: targetRecordId, key: targetKey, kind: 'missing' });
          setFileTextPreviewOpen(true);
          emitDetailFeedback('copyFileMissing');
        } else {
          setFileTextPreviewError({ recordId: targetRecordId, key: targetKey, kind: 'unavailable' });
          setFileTextPreviewOpen(true);
          emitDetailFeedback('previewUnavailable');
        }
      })
      .finally(() => {
        if (req === fileTextPreviewRequestRef.current) {
          fileTextPreviewLoadingRef.current = false;
          setFileTextPreviewLoading(false);
        }
      });
  };
  const hideCopyPasteForUnavailableView = (inImageTextMode && !hasOcrText)
    || (showingImageDataPreview && imageDataPreviewState === 'error')
    || (inFileContentMode && !showingFileTextPreview);
  const showToolbarCopy = Boolean(snapshot.capabilities.clipboardWrite && !snapshot.storageError && !hideCopyPasteForUnavailableView);
  const showToolbarPaste = showToolbarCopy && Boolean(snapshot.capabilities.autoPaste);
  const handleToolbarCopy = () => {
    if (activeDetailView === 'ocr' && showingImageText && current) {
      return copyDerivedText(ocrText, current.id, 'copiedOcr');
    }
    if (activeDetailView === 'fileContent') {
      return copyFileContent();
    }
    if (activeDetailView === 'imageDataPreview') {
      return copyPreviewImage();
    }
    if (activeDetailView === 'jsonPretty' && derivedJsonText !== null && current) {
      return copyDerivedText(derivedJsonText, current.id, 'copiedJsonPretty');
    }
    if (activeDetailView === 'jsonMinified' && derivedJsonText !== null && current) {
      return copyDerivedText(derivedJsonText, current.id, 'copiedJsonMinified');
    }
    if (activeDetailView === 'decoded' && derivedDecodedText !== null && current) {
      return copyDerivedText(derivedDecodedText, current.id, 'copiedDecoded');
    }
    if (activeDetailView === 'markdownPreview' && markdownPreview !== null && current) {
      return copyDerivedText(markdownPreview.plainText, current.id, 'copiedPlainText');
    }
    return copyCurrentRecord();
  };
  const handleToolbarPaste = () => {
    if (activeDetailView === 'ocr' && showingImageText && current) {
      return pasteDerivedText(ocrText, current.id, 'pastedOcr');
    }
    if (activeDetailView === 'fileContent') {
      return pasteFileContent();
    }
    if (activeDetailView === 'imageDataPreview') {
      return pastePreviewImage();
    }
    if (activeDetailView === 'jsonPretty' && derivedJsonText !== null && current) {
      return pasteDerivedText(derivedJsonText, current.id, 'pastedJsonPretty');
    }
    if (activeDetailView === 'jsonMinified' && derivedJsonText !== null && current) {
      return pasteDerivedText(derivedJsonText, current.id, 'pastedJsonMinified');
    }
    if (activeDetailView === 'decoded' && derivedDecodedText !== null && current) {
      return pasteDerivedText(derivedDecodedText, current.id, 'pastedDecoded');
    }
    if (activeDetailView === 'markdownPreview' && markdownPreview !== null && current) {
      return pasteDerivedText(markdownPreview.plainText, current.id, 'pastedPlainText');
    }
    return pasteCurrentRecord();
  };
  const showToolbarTranslate = switchingCold ? Boolean(retainedActions?.showTranslate) : Boolean(canTranslate);
  const linkPreviewKey = active && native && linkPreviewEnabled && isHttpLinkRecord && current && !translateActive
    ? `${linkPreviewCacheEpoch}:${current.id}:${current.text}`
    : null;
  const activeLinkPreviewTargetRef = useRef<{
    key: string;
    recordId: string;
    inFlight: boolean;
    completedByEvent: boolean;
    stage2Timer: number | null;
  } | null>(null);
  useEffect(() => {
    if (!active || !native) return;
    let disposed = false;
    const subscription = listen<LinkPreviewUpdatedPayload>('clipboard_link_preview_updated', ({ payload }) => {
      if (disposed || !payload) return;
      const target = activeLinkPreviewTargetRef.current;
      if (!target || payload.recordId !== target.recordId) return;
      if (target.stage2Timer !== null) {
        window.clearTimeout(target.stage2Timer);
        target.stage2Timer = null;
      }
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
      stage2Timer: null as number | null,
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
          } else {
            target.stage2Timer = window.setTimeout(() => {
              target.stage2Timer = null;
              if (disposed || target.completedByEvent || activeLinkPreviewTargetRef.current !== target) return;
              target.inFlight = false;
              setLinkPreview((prev) => (prev && prev.key === keyAtStart ? { key: keyAtStart, data: { ...prev.data, imagePending: false } } : prev));
              setLinkPreviewLoading(false);
            }, LINK_PREVIEW_STAGE2_TIMEOUT_MS);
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
      if (target.stage2Timer !== null) {
        window.clearTimeout(target.stage2Timer);
        target.stage2Timer = null;
      }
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
  const detailTypeLabel = resolveDetailTypeLabel(current, effectiveTextSubtype, emailDomain, t);
  const isMultiFile = current?.kind === 'files' && totalFilesCount > 1;
  const detailSizeLabel = resolveDetailSizeLabel(current, showingImageText || isMultiFile);
  const copiedTimeLabel = current ? formatCopiedTime(current.date) : null;
  const toolbarModeKey = current?.id ?? '';
  const renderDetailModeTabs = <T extends string>(
    modeKey: string,
    ariaLabel: string,
    tabs: readonly T[],
    activeTab: T,
    labels: Record<T, string>,
    onSelect: (next: T) => void,
  ) => (
    <div
      key={`${toolbarModeKey}:${modeKey}`}
      className="clipboard-detail-mode"
      role="tablist"
      aria-label={ariaLabel}
      aria-orientation="horizontal"
      data-tauri-drag-region="false"
      onKeyDown={(event) => handleTablistKeyDown(event, tabs, activeTab, onSelect)}
    >
      {tabs.map((tabId) => {
        const selected = tabId === activeTab;
        return (
          <button
            key={tabId}
            type="button"
            role="tab"
            data-tab={tabId}
            aria-selected={selected}
            tabIndex={selected ? 0 : -1}
            onClick={() => onSelect(tabId)}
          >
            {labels[tabId]}
          </button>
        );
      })}
    </div>
  );
  let toolbarMode: ReactNode = null;
  if (showImageModeSwitch) {
    toolbarMode = renderDetailModeTabs(
      'image',
      t('clipboardImageViewMode'),
      IMAGE_VIEW_TABS,
      inImageTextMode ? 'text' : 'image',
      { image: t('clipboardImage'), text: t('text') },
      selectImageViewMode,
    );
  } else if (canPreviewImageData) {
    toolbarMode = renderDetailModeTabs(
      'image-data',
      t('clipboardImageDataViewMode'),
      IMAGE_DATA_VIEW_TABS,
      showingImageDataPreview ? 'preview' : 'raw',
      { raw: t('clipboardDetailRawSource'), preview: t('clipboardImagePreview') },
      selectImageDataViewMode,
    );
  } else if (canPreviewFileText) {
    toolbarMode = renderDetailModeTabs(
      'file',
      t('clipboardFileViewMode'),
      FILE_VIEW_TABS,
      inFileContentMode ? 'content' : 'file',
      { file: t('clipboardFile'), content: t('clipboardFileContent') },
      selectFileViewMode,
    );
  } else if (canSwitchJsonView) {
    toolbarMode = renderDetailModeTabs(
      'json',
      t('clipboardJsonViewMode'),
      JSON_VIEW_TABS,
      activeJsonMode,
      { raw: t('clipboardDetailRawSource'), pretty: t('clipboardJsonPretty'), minified: t('clipboardJsonMinified') },
      setJsonViewMode,
    );
  } else if (canSwitchDecodedView && smart?.kind === 'decoded') {
    toolbarMode = renderDetailModeTabs(
      'decoded',
      t('clipboardDecodedViewMode'),
      DECODED_VIEW_TABS,
      activeDecodedMode,
      { raw: t('clipboardDetailRaw'), decoded: t(DECODED_TAB_LABEL_KEYS[smart.encoding]) },
      setDecodedViewMode,
    );
  } else if (canSwitchMarkdownView) {
    toolbarMode = renderDetailModeTabs(
      'markdown',
      t('clipboardMarkdownViewMode'),
      MARKDOWN_VIEW_TABS,
      activeMarkdownMode,
      { raw: t('clipboardDetailRawSource'), preview: t('clipboardImagePreview') },
      setMarkdownViewMode,
    );
  } else if (canSwitchTableView) {
    toolbarMode = renderDetailModeTabs(
      'table',
      t('clipboardTableViewMode'),
      TABLE_VIEW_TABS,
      activeTableMode,
      { raw: t('clipboardDetailRaw'), table: t('clipboardTableTab') },
      setTableViewMode,
    );
  } else if (canSwitchCurlView) {
    toolbarMode = renderDetailModeTabs(
      'curl',
      t('clipboardCurlViewMode'),
      CURL_VIEW_TABS,
      activeCurlMode,
      { raw: t('clipboardDetailRaw'), request: t('clipboardCurlTab') },
      setCurlViewMode,
    );
  } else if (canSwitchUrlView) {
    toolbarMode = renderDetailModeTabs(
      'url',
      t('clipboardUrlViewMode'),
      URL_VIEW_TABS,
      activeUrlMode,
      { raw: t('clipboardDetailRawLink'), params: t('clipboardUrlParamsTab') },
      setUrlViewMode,
    );
  }
  const ocrCharacterCount = useMemo(
    () => (showingImageText ? countUnicodeScalars(ocrText) : null),
    [showingImageText, ocrText],
  );
  const derivedTextForCount = derivedJsonText ?? derivedDecodedText ?? markdownPreview?.plainText ?? null;
  const derivedTextCharacterCount = useMemo(
    () => (derivedTextForCount !== null ? countUnicodeScalars(derivedTextForCount) : null),
    [derivedTextForCount],
  );
  const isCurrentLocalSvg = Boolean(
    current?.kind === 'files' && current.files.length === 1 && isSvgFilePath(current.files[0].path),
  );
  const triggerImagePaletteExtract = (recordId: string, img: HTMLImageElement) => {
    if (!imagePaletteEnabled) return;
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
      if (paletteCacheRef.current.size >= MAX_PALETTE_CACHE_ENTRIES) {
        const oldest = paletteCacheRef.current.keys().next().value;
        if (oldest !== undefined) paletteCacheRef.current.delete(oldest);
      }
      paletteCacheRef.current.set(targetRecordId, colors);
      setImagePalette(colors);
    }, 0);
  };
  const handlePreviewImageLoad = (recordId: string, img: HTMLImageElement) => {
    previewImgRef.current = img;
    triggerImagePaletteExtract(recordId, img);
  };
  useEffect(() => {
    if (!active || !singleImage || !imagePaletteEnabled || !current) return;
    const img = previewImgRef.current;
    if (img && img.complete && img.naturalWidth > 0) {
      triggerImagePaletteExtract(current.id, img);
    }
  }, [active, singleImage, imagePaletteEnabled, current?.id]);
  const triggerCurrentImageEnlarge = (): Promise<boolean> => {
    if (!current) return Promise.resolve(false);
    if (isCurrentLocalSvg) return enlargeLocalSvgImage(previewImgRef.current, current.width, current.height);
    return enlargeRecordImage(current.id);
  };
  const isSingleImageFile = Boolean(imageFilePreviewEnabled && current?.kind === 'files' && isSingleImage(current.files) && !localImageFailed);
  const renderFilesCard = () => (
    <ClipboardFilesCard
      entries={displayedFiles}
      totalCount={totalFilesCount}
      loadingMore={loadingMoreFiles}
      loadMoreError={loadMoreFilesError}
      onLoadMore={hasMoreFiles ? () => { void loadMoreFiles(); } : undefined}
      canCopy={canCopyDerived}
      onCopy={copyDerivedText}
      onOpenFile={snapshot.capabilities.clipboardOpenTarget ? (index) => openFile(index) : undefined}
      openLabel={t('clipboardOpenFile')}
      t={t}
    />
  );
  const renderImagePreviewContent = () => current ? <>
    <ImagePreview
      key={current.id}
      recordId={current.id}
      native={native}
      active={active}
      maxDisplayHeight={isSingleImageFile ? FILE_IMAGE_OVERVIEW_HEIGHT : undefined}
      overviewStage={isSingleImageFile}
      detailScope
      loadDelayMs={isSingleImageFile ? detailImageLoadDelayRef.current : 0}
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
    {imagePaletteEnabled && <ClipboardImagePalette colors={imagePalette} reserveSlot={isSingleImageFile} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
    {imageQrEnabled && current.kind === 'image' && <ClipboardImageQrBar codes={qrCodes} canCopy={canCopyDerived} canOpen={native && snapshot.capabilities.clipboardOpenTarget} onCopy={copyDerivedText} onOpenUrl={openQrUrl} t={t} />}
    {displayedFiles.length > 0 && renderFilesCard()}
  </> : null;
  const shownBookmarkGroup = shown?.bookmarkId
    ? snapshot.bookmarkGroups.find((group) => group.id === shown.bookmarkId) ?? null
    : null;
  const shownBookmarkColor = shownBookmarkGroup ? bookmarkColorVar(shownBookmarkGroup.color) : undefined;
  const shownBookmarked = shownBookmarkGroup !== null;
  const externalInertDimmed = Boolean(snapshot.window.recordsEditorOpen) && editing === null && !confirmDelete && !pickingBookmark && !creatingBookmark;
  let detailActionRecordId = shown?.id ?? '';
  if (shown && activeDetailView !== 'default') {
    detailActionRecordId = activeDetailView === 'decoded' && smart?.kind === 'decoded'
      ? `${shown.id}:decoded:${smart.encoding}`
      : `${shown.id}:${activeDetailView}`;
  }
  const renderTextDetailContent = (record: ClipboardDetailData) => {
    const recordKey = `${record.id}:${record.text.length}`;
    if (showingImageDataPreview && smart?.kind === 'imageData' && imageDataSrc) {
      return <ClipboardImageDataPreview
        imageData={smart}
        src={imageDataSrc}
        canEnlarge={enlargeInteractive && snapshot.capabilities.nativeChrome}
        onEnlarge={(img) => enlargeSmartImage(smart, imageDataSrc, img)}
        onImageReady={(img) => { smartImagePreviewImgRef.current = img; }}
        onLoadStateChange={setImageDataPreviewState}
        t={t}
      />;
    }
    if (showingMarkdownPreview && markdownPreview) {
      return <ClipboardMarkdownPreview
        blocks={markdownPreview.blocks}
        onOpenLink={native && snapshot.capabilities.clipboardOpenTarget ? (href) => { void openQrUrl(href); } : undefined}
        t={t}
      />;
    }
    if (showingTablePreview && tablePreview) {
      return <ClipboardTablePreview table={tablePreview} />;
    }
    if (showingCurlPreview && curlPreview) {
      return <ClipboardCurlPreview
        request={curlPreview}
        recordKey={recordKey}
        canCopy={canCopyDerived}
        onCopy={copyDerivedText}
        t={t}
      />;
    }
    if (showingUrlParamsPreview && urlParamsPreview) {
      return <ClipboardUrlParamsPreview
        parsed={urlParamsPreview}
        recordKey={recordKey}
        canCopy={canCopyDerived}
        onCopy={copyDerivedText}
        t={t}
      />;
    }
    return <>
      {activeLinkPreviewImage && <LinkPreviewCover
        key={activeLinkPreviewImage}
        src={activeLinkPreviewImage}
        alt={activeLinkPreviewTitle ?? ''}
        onError={() => setLinkPreviewImageFailed(true)}
      />}
      {isHttpLinkRecord && linkPreviewEnabled
        ? <ClipboardUrlCard
          source={<ClipboardTextPreview as="div" text={displayedText} recognized={recognizedText} showInvisible={showInvisibleCharacters} className="clipboard-detail-text" data-tauri-drag-region="false" />}
          sourceText={current?.text ?? displayedText}
          title={activeLinkPreviewTitle}
          finalUrl={activeLinkPreviewFinalUrl}
          recordKey={recordKey}
          canCopy={canCopyDerived}
          onCopy={copyDerivedText}
          t={t}
        />
        : <ClipboardTextPreview as="div" text={displayedText} recognized={displayedRecognizedText} showInvisible={showInvisibleCharacters} className="clipboard-detail-text" data-tauri-drag-region="false" />}
      {smart?.kind === 'color' && <ClipboardColorCard color={smart} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'timestamp' && <ClipboardTimestampCard timestamp={smart} locale={language} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'datetime' && <ClipboardDateTimeCard dateTime={smart} locale={language} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'jwt' && <ClipboardJwtCard jwt={smart} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'cron' && <ClipboardCronCard cron={smart} locale={language} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'math' && <ClipboardMathCard math={smart} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'number' && <ClipboardNumberCard number={smart} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'id' && <ClipboardIdCard idInfo={smart} locale={language} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'ip' && <ClipboardIpCard ipInfo={smart} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
    </>;
  };
  return <section ref={panel} tabIndex={-1} inert={Boolean(snapshot.window.recordsEditorOpen) || editing !== null || confirmDelete || pickingBookmark || creatingBookmark} data-external-inert={externalInertDimmed || undefined} className="history-panel clipboard-detail" data-translate-view={translateActive || undefined} data-switching={(!translateActive && (!current || loading)) || undefined} aria-label={t('clipboardDetailsRegion')} aria-busy={translateActive ? translateBusy || busy : loading} onMouseDownCapture={(event) => {
    const target = event.target;
    if (!(target instanceof Element)) return;
    if (target.closest('.clipboard-editor-layer, .clipboard-delete-confirm, [role=dialog], [role=menu], [role=listbox]')) return;
    if (target.closest('button, [role="tab"], [role="button"], [role="scrollbar"], a[href], input, textarea, select, [contenteditable="true"], [tabindex]:not([tabindex="-1"])')) return;
    if (panel.current && document.activeElement !== panel.current) {
      panel.current.focus({ preventScroll: true });
    }
  }} onKeyDown={(event) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === 'Home' || event.key === 'End') {
      event.preventDefault();
      return;
    }
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const target = event.target;
    if ((event.key === ' ' || event.code === 'Space')
      && target instanceof Element
      && target.closest('.clipboard-image-trigger, .clipboard-smart-image-trigger, [role="tab"]')) {
      event.stopPropagation();
      return;
    }
    if (event.key !== 'PageDown' && event.key !== 'PageUp') return;
    if (target instanceof Element && target.closest('input, textarea, select, [contenteditable="true"], [role="dialog"], [role="menu"], [role="listbox"], [role="scrollbar"]')) return;
    event.preventDefault();
    scrollDetail(event.key === 'PageDown' ? 'pageDown' : 'pageUp');
  }}>
    {translateActive ? <Suspense fallback={null}><LazyClipboardDetailTranslate
      t={t}
      snapshot={snapshot}
      command={command}
      native={native}
      active={translateActive}
      recordId={id ?? null}
      busy={busy}
      session={translationSession}
      onExitTranslate={exitDetailMode}
    /></Suspense> : <>
      <ActivityBeam label={t('working')} active={active && (loading || busy || enlarging || linkPreviewLoading || fileTextPreviewLoading || imageOcrLoading)} />
      <header className="clipboard-detail-toolbar" data-tauri-drag-region>
        {toolbarMode}
        {shown && <RecordActions detailMode recordId={detailActionRecordId} allowMarkedDelete t={t} native={native && current !== null && !loading} favorite={shownBookmarked} pinned={shown.isPinned} noted={Boolean(shown.title)} bookmarkColor={shownBookmarkColor} bookmarkOpensDialog={snapshot.bookmarkGroups.length !== 1} deleteLabel={t('deleteClipboard')}
          onOpenTarget={openTargetAction}
          onCopy={showToolbarCopy ? handleToolbarCopy : undefined}
          onPaste={showToolbarPaste ? handleToolbarPaste : undefined}
          translateActive={false}
          onTranslate={showToolbarTranslate ? () => action('translate') : undefined}
          onNote={() => { if (current && !snapshot.window.recordsEditorOpen && editing === null) { setConfirmDelete(false); setPickingBookmark(false); setCreatingBookmark(false); setEditing({ id: current.id }); } }} onUpdate={(type) => { if (type === 'delete') { requestDelete(); return false; } if (type === 'favorite') return triggerBookmark(); return action(type); }} busy={busy} retainDelete />}
      </header>
      <HistoryList
        scrollOnly
        active={active}
        contentKey={`${current?.id ?? ''}:${current?.kind ?? ''}:${current?.text.length ?? 0}:${ocrText.length}:${displayedFiles.length}:${totalFilesCount}:${loading}:${failed ?? ''}:${showingImageDataPreview}:${inImageTextMode}:${activeImageOcr?.status ?? ''}:${showingFileTextPreview}:${activeFileTextPreview?.key ?? ''}:${activeJsonMode}:${activeDecodedMode}:${activeMarkdownMode}:${activeTableMode}:${activeCurlMode}:${activeUrlMode}:${linkPreviewEnabled}:${linkPreviewKey ?? ''}:${activeLinkPreviewImage ?? ''}:${activeLinkPreviewTitle ?? ''}:${activeLinkPreviewFinalUrl ?? ''}:${imagePalette.length}:${qrCodes.length}:${localImageFailed}:${singleImage}:${showInvisibleCharacters}`}
        scrollLabel={t('scrollClipboardDetailsAria')}
        list={list}
        pinnedList={pinned}
        pinned={[]}
        onNearEnd={() => { if (hasMoreFiles && !loadMoreFilesError) void loadMoreFiles(); }}
      >
        {current && inImageTextMode && !showingImageText ? (
          imageOcrLoading
            ? <div className="history-empty clipboard-ocr-status" role="status">{t('clipboardImageOcrLoading')}</div>
            : imageOcrError
              ? <div className="history-empty clipboard-ocr-status" role="alert"><span>{t('clipboardImageOcrFailed')}</span><button type="button" onClick={() => { requestImageOcr(current.id); }}>{t('retry')}</button></div>
              : imageOcrEmpty
                ? <div className="history-empty clipboard-ocr-status" role="status">{t('clipboardImageOcrEmpty')}</div>
                : null
        ) : current ? <div className="clipboard-detail-content" key={current.id}>
          {current.kind === 'text'
            ? renderTextDetailContent(current)
            : showingImageText
              ? <div className="clipboard-detail-text" data-tauri-drag-region="false">{ocrText}</div>
            : singleImage
              ? renderImagePreviewContent()
              : inFileContentMode && showingFileTextPreview && activeFileTextPreview
                ? <>
                  <ClipboardTextPreview
                    as="div"
                    text={activeFileTextPreview.text}
                    filePreviewMode={activeFileTextPreview.isCode ? 'code' : 'prose'}
                    className="clipboard-detail-text"
                    data-tauri-drag-region="false"
                  />
                  {activeFileTextPreview.truncated && <div className="clipboard-file-preview-notice-row"><div className="clipboard-file-preview-notice" role="status">{t('clipboardFileContentTruncated')}</div></div>}
                </>
                  : inFileContentMode && activeFileTextPreviewError
                  ? <div className="history-empty clipboard-ocr-status" role="status">
                    {t(FILE_TEXT_PREVIEW_ERROR_KEYS[activeFileTextPreviewError])}
                  </div>
                  : renderFilesCard()}
        </div> : failed ? <div className="history-empty" role="alert">{t(failed === 'unavailable' ? 'clipboardDetailUnavailable' : 'clipboardDetailLoadError')}{failed === 'retry' && <button type="button" onClick={() => { if (subFailed.current) setSubAttempt((value) => value + 1); setAttempt((value) => value + 1); }}>{t('retry')}</button>}</div> : null}
      </HistoryList>
      {current ? <footer className="clipboard-detail-metadata">
        <div><span>{t('clipboardDetailApplication')}</span><RecordHeading date={current.date} label={current.sourceApp?.name ?? 'Nami'} sourceApp={current.sourceApp} decorativeIcon /></div>
        {detailTypeLabel !== null && <div data-meta="type"><span>{t('clipboardDetailType')}</span><span>{detailTypeLabel}</span></div>}
        {isMultiFile || (current.kind === 'files' && detailSizeLabel === null)
          ? <div data-meta="count"><span>{t('clipboardDetailCount')}</span><span>{totalFilesCount.toLocaleString('en')}</span></div>
          : current.kind === 'text' || showingImageText
            ? <div data-meta="characters"><span>{t('clipboardDetailCharacters')}</span><span>{(current.kind === 'text' ? (derivedTextCharacterCount ?? current.characterCount ?? countUnicodeScalars(current.text)) : ocrCharacterCount)?.toLocaleString('en')}</span></div>
            : <div data-meta="size"><span>{t('clipboardDetailSize')}</span><span>{detailSizeLabel ?? '—'}</span></div>}
        {copiedTimeLabel !== null && <div data-meta="copied"><span>{t('clipboardDetailCopied')}</span><time dateTime={current.date}>{copiedTimeLabel}</time></div>}
      </footer> : loading && shown ? <footer className="clipboard-detail-metadata" aria-hidden="true" style={{ visibility: 'hidden' }}><div /><div /><div /><div /></footer> : null}
    </>}
    {editing && (() => {
      const editingBookmarkMarked = Boolean(
        current?.id === editing.id
        && current.bookmarkId
        && snapshot.bookmarkGroups.some((group) => group.id === current.bookmarkId),
      );
      const editingConfirmDelete = current?.id === editing.id
        ? shouldConfirmRecordDelete(
          snapshot.clipboardControls.deleteConfirmPolicy,
          current.isPinned,
          editingBookmarkMarked,
        )
        : false;
      const editingDeleteDescription = current?.id === editing.id
        ? markedDeleteDescription(t, {
          isPinned: current.isPinned,
          isFavorite: editingBookmarkMarked,
        })
        : undefined;
      return <ClipboardEditor
        recordId={editing.id}
        t={t}
        portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined}
        confirmDelete={editingConfirmDelete}
        deleteDescription={editingDeleteDescription}
        deleteRecord={async () => {
          if (processing.current) return false;
          await invoke('clipboard_record_update', { recordId: editing.id, action: 'delete' });
          invalidateRecordCaches(editing.id);
          emitPortableFeedback('deleted');
          return true;
        }}
        onClose={() => setEditing(null)}
        onSaved={(saved) => {
          emitPortableFeedback('saved');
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
                }
                : {}),
            };
            cachePut(next);
            return next;
          });
        }}
        onReturnFocus={(deleted) => { if (!deleted) returnFocusAction.current = 'note'; }}
      />;
    })()}
    {confirmDelete && current && <ClipboardDeleteConfirm t={t} native={native} portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined} description={markedDeleteDescription(t, { isPinned: current.isPinned, isFavorite: Boolean(current.bookmarkId && snapshot.bookmarkGroups.some((group) => group.id === current.bookmarkId)) })} onCancel={() => { returnFocusAction.current = 'delete'; setConfirmDelete(false); }} onConfirm={() => { setConfirmDelete(false); void action('delete'); }} />}
    {creatingBookmark && current && <BookmarkGroupDialog
      mode="create"
      groups={snapshot.bookmarkGroups}
      native={native}
      portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined}
      t={t}
      onCancel={() => { returnFocusAction.current = 'favorite'; setCreatingBookmark(false); }}
      onSaved={(saved) => {
        returnFocusAction.current = 'favorite';
        setCreatingBookmark(false);
        void setRecordBookmark(saved.id);
      }}
    />}
    {pickingBookmark && current && <BookmarkPickerDialog
      groups={snapshot.bookmarkGroups}
      currentBookmarkId={current.bookmarkId ?? null}
      native={native}
      portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined}
      t={t}
      onCancel={() => { returnFocusAction.current = 'favorite'; setPickingBookmark(false); }}
      onSelect={(nextBookmarkId) => {
        returnFocusAction.current = 'favorite';
        setPickingBookmark(false);
        void setRecordBookmark(nextBookmarkId);
      }}
    />}
  </section>;
});
