import { clipboardOpenTarget, normalizeTextOpenTargetKind, resolveClipboardFileErrorFeedback, type TextOpenTargetKind } from './openTarget';
import { lazy, memo, Suspense, useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { ViewProps } from '../App';
import { extractChangedRecordIds, hasEnlargedPreview, type ClipboardChangedPayload } from '../shared/contracts';
import { RecordActions } from '../shared/RecordActions';
import { RecordHeading } from '../shared/RecordHeading';
import { ActivityBeam } from '../shared/ActivityBeam';
import { HistoryList, scrollViewportPage } from '../shared/HistoryList';
import { CLIPBOARD_BLOCKING_OVERLAY_SELECTOR, CLIPBOARD_DETAIL_ACTION_EVENT, dispatchClearClipboardCommandHints, dispatchClipboardDetailAction, type ClipboardDetailAction } from '../shared/clipboardRightKeys';
import { detailPageScrollDirection, isDetailPageScrollBound } from '../shared/clipboardShortcuts';
import { useClipboardEscape } from '../shared/clipboardEscape';
import { suppressHover } from '../shared/windowMoveGuard';
import { ClipboardDeleteConfirm, markedDeleteDescription } from './ClipboardDeleteConfirm';
import { BookmarkGroupDialog } from './BookmarkGroupDialog';
import { BookmarkPickerDialog } from './BookmarkPickerDialog';
import { CLIPBOARD_FILE_STATUS_EVENT, dispatchLocalClipboardFeedback, dispatchLocalClipboardFileStatus, resolveCopyFeedbackKind, resolvePasteFeedbackKind, resolveUpdatedPinState, type ClipboardFeedbackKind, type ClipboardFileStatusDetail } from './clipboardFeedback';
import { bookmarkColorVar, MAX_RECORD_BOOKMARKS, resolveRecordBookmarkIds, type BookmarkGroup } from '../shared/bookmarks';
import { ImagePreview, isSingleImage, isSvgFilePath, type FileEntry } from './ClipboardMedia';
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
  ClipboardNumberCard,
  ClipboardTimestampCard,
  ClipboardUrlCard,
} from './ClipboardSmartDetail';
import { ClipboardCurlPreview } from './ClipboardCurlPreview';
import { ClipboardTablePreview } from './ClipboardTablePreview';
import { ClipboardUrlParamsPreview } from './ClipboardUrlParamsPreview';
import { ClipboardTextPreview } from './ClipboardTextPreview';
import { LinkPreviewCover } from './LinkPreviewCover';
import { pruneExpiredLinkPreviewCaches } from './linkPreview';
import { useDetailLinkPreview } from './useDetailLinkPreview';
import { useDetailRecordCaches } from './useDetailRecordCaches';
import {
  CURL_VIEW_TABS,
  FILE_TEXT_PREVIEW_ERROR_KEYS,
  FILE_VIEW_TABS,
  formatCopiedTime,
  IMAGE_DATA_VIEW_TABS,
  IMAGE_VIEW_TABS,
  JSON_VIEW_TABS,
  MARKDOWN_VIEW_TABS,
  resolveDetailSizeLabel,
  resolveDetailTypeLabel,
  resolveLocalImageVersion,
  resolvePaletteCacheKey,
  sameDetail,
  sameFileEntries,
  TABLE_VIEW_TABS,
  URL_VIEW_TABS,
  type ClipboardDetailData,
  type FileEntriesPagePayload,
  type FileTextPreviewPayload,
} from './detailViewDescriptors';
import { isTranslatableTextKind } from './contentRecognition';
import { countUnicodeScalars, splitLargeDetailChunks, truncatePreviewByParagraphBytes } from './previewText';
import { extractImagePalette, releaseImagePaletteCanvas } from './imagePalette';
import { prepareSmartImageForEnlarge, rasterizeVectorImageForEnlarge } from './imageDataExport';
import { analyzeDetailText, buildSmartImageDataSrc, formatSmartJson, formatSmartXml, markdownToPlainText, parseCurlRequest, parseMarkdownBlocks, parseTableData, parseUrlQueryParams, type SmartImageData } from './smartDetail';
import { resolveLanguage, type MessageKey } from '../shared/i18n';
import { shouldConfirmRecordDelete } from '../shared/clipboardShortcuts';
import { isEffectiveLinkPreviewEnabled, isResolvedSmartViewEnabled, resolveSmartViews, smartViewsSignature } from '../shared/smartViews';
import type { ClipboardResult } from '../shared/contracts';
import { classifyRecordTextSubtype, type ClipboardTextSubtype } from './useClipboard';
import './clipboard.css';

const LazyClipboardEditor = lazy(() => import('./ClipboardEditor').then((module) => ({ default: module.ClipboardEditor })));
const LazyClipboardDetailTranslate = lazy(() => import('./ClipboardTranslatePane').then((module) => ({ default: module.ClipboardDetailTranslateHost })));
const LazyClipboardMarkdownPreview = lazy(() => import('./ClipboardMarkdownPreview').then((module) => ({ default: module.ClipboardMarkdownPreview })));

import { classifyImageOcrError, DetailModeTabs, IMAGE_OCR_ERROR_KEYS, type ImageOcrErrorKind } from './DetailModeTabs';

export type { ClipboardDetailData };

const DETAIL_FILES_PAGE_SIZE = 80;
const MAX_DETAIL_DISPLAYED_FILES = 800;

const QR_PREVIEW_DWELL_MS = 150;
const FILE_IMAGE_OVERVIEW_HEIGHT = 240;
const RAPID_SWITCH_THRESHOLD_MS = 120;
const RAPID_IMAGE_LOAD_DELAY_MS = 70;
// Link previews outlive the detail component when the pane hibernates.
let lastExternalCacheClearEpoch = 0;

export type ClipboardDetailProps = ViewProps & { cacheClearEpoch?: number; embedded?: boolean };

export const ClipboardDetail = memo(function ClipboardDetail({ snapshot, native, t, command, cacheClearEpoch, embedded = false }: ClipboardDetailProps) {
  const id = snapshot.window.clipboardDetailId;
  const active = snapshot.window.clipboardVisible && snapshot.window.clipboardDetailVisible;
  const isClosing = snapshot.window.clipboardVisible && !snapshot.window.clipboardDetailVisible && snapshot.window.rightExtent > 0;
  const visuallyOpen = active || isClosing;
  const activeRef = useRef(active);
  activeRef.current = active;
  const [detail, setDetail] = useState<ClipboardDetailData | null>(null);
  const [failed, setFailed] = useState<'unavailable' | 'retry' | null>(null);
  const [loading, setLoading] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [busy, setBusy] = useState(false);
  const [enlarging, setEnlarging] = useState(false);
  const [imageViewMode, setImageViewMode] = useState<'image' | 'text'>('image');
  const imageViewModeRef = useRef(imageViewMode);
  imageViewModeRef.current = imageViewMode;
  const [imageOcr, setImageOcr] = useState<{ recordId: string; status: 'loading' | 'ready' | 'empty' | 'error'; text?: string; errorKind?: ImageOcrErrorKind } | null>(null);
  const imageOcrRef = useRef(imageOcr);
  imageOcrRef.current = imageOcr;
  const requestImageOcrRef = useRef<((recordId: string, recordKind?: string) => void) | null>(null);
  const [imageDataPreviewOpen, setImageDataPreviewOpen] = useState(false);
  const [imageDataPreviewState, setImageDataPreviewState] = useState<'loading' | 'ready' | 'error'>('loading');
  const [jsonViewMode, setJsonViewMode] = useState<'raw' | 'pretty' | 'minified'>('raw');
  const [markdownViewMode, setMarkdownViewMode] = useState<'raw' | 'preview'>('raw');
  const [tableViewMode, setTableViewMode] = useState<'raw' | 'table'>('raw');
  const [curlViewMode, setCurlViewMode] = useState<'raw' | 'request'>('raw');
  const [urlViewMode, setUrlViewMode] = useState<'raw' | 'params'>('raw');
  const [fileTextPreviewOpen, setFileTextPreviewOpen] = useState(false);
  const [fileTextPreview, setFileTextPreview] = useState<{ key: string; text: string; isCode: boolean; truncated: boolean } | null>(null);
  const [fileTextPreviewLoading, setFileTextPreviewLoading] = useState(false);
  const [fileTextPreviewError, setFileTextPreviewError] = useState<{ recordId: string; key: string; kind: 'empty' | 'missing' | 'denied' | 'unavailable' } | null>(null);
  const [extraFiles, setExtraFiles] = useState<{ recordId: string; entries: FileEntry[] } | null>(null);
  const [loadingMoreFiles, setLoadingMoreFiles] = useState(false);
  const [loadMoreFilesError, setLoadMoreFilesError] = useState(false);
  const [qrCodes, setQrCodes] = useState<string[]>([]);
  const [imagePalette, setImagePalette] = useState<string[]>([]);
  const [localImageFailed, setLocalImageFailed] = useState(false);
  const [openTargetKind, setOpenTargetKind] = useState<TextOpenTargetKind | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [pickingBookmark, setPickingBookmark] = useState(false);
  const [creatingBookmark, setCreatingBookmark] = useState<{ draftBookmarkIds: string[] } | null>(null);
  const [editing, setEditing] = useState<{ id: string } | null>(null);
  const inlineModalOpen = Boolean(snapshot.window.recordsEditorOpen) || editing !== null || confirmDelete || pickingBookmark || creatingBookmark !== null;
  useEffect(() => {
    if (!inlineModalOpen) return;
    suppressHover();
    return () => { suppressHover(); };
  }, [inlineModalOpen]);
  const [editRevision, setEditRevision] = useState(0);
  const invalidateLinkPreviewRecordRef = useRef<(recordId: string) => void>(() => {});
  const invalidateLinkPreviewEpochRef = useRef<() => void>(() => {});
  const linkPreviewEpochRef = useRef(0);
  const smartViews = useMemo(
    () => resolveSmartViews(snapshot.clipboardControls.smartViews),
    [snapshot.clipboardControls.smartViews],
  );
  const linkPreviewEnabled = isEffectiveLinkPreviewEnabled(snapshot.clipboardControls);
  const linkPreviewEnabledRef = useRef(linkPreviewEnabled);
  linkPreviewEnabledRef.current = linkPreviewEnabled;
  const filePreviewEnabled = isResolvedSmartViewEnabled(smartViews, 'filePreview');
  const imageFilePreviewEnabled = isResolvedSmartViewEnabled(smartViews, 'imageFilePreview');
  const imagePaletteEnabled = isResolvedSmartViewEnabled(smartViews, 'imagePalette');
  const imageQrEnabled = isResolvedSmartViewEnabled(smartViews, 'imageQr');
  const jsonSmartViewEnabled = isResolvedSmartViewEnabled(smartViews, 'json');
  const markdownSmartViewEnabled = isResolvedSmartViewEnabled(smartViews, 'markdown');
  const tableSmartViewEnabled = isResolvedSmartViewEnabled(smartViews, 'table');
  const curlSmartViewEnabled = isResolvedSmartViewEnabled(smartViews, 'curl');
  const urlParamsSmartViewEnabled = isResolvedSmartViewEnabled(smartViews, 'urlParams');
  const inlineImageSmartViewEnabled = isResolvedSmartViewEnabled(smartViews, 'inlineImage');
  const showInvisibleCharacters = Boolean(snapshot.clipboardControls.showInvisibleCharacters);
  const operation = useRef(0);
  const processing = useRef(false);
  const enlargingRef = useRef(false);
  const previewImgRef = useRef<{ key: string | null; img: HTMLImageElement } | null>(null);
  const smartImagePreviewImgRef = useRef<HTMLImageElement | null>(null);
  const panel = useRef<HTMLElement>(null);
  const returnFocusAction = useRef<'note' | 'delete' | 'favorite' | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const pinned = useRef<HTMLDivElement>(null);
  const fileTextPreviewRequestRef = useRef(0);
  const fileTextPreviewLoadingRef = useRef(false);
  const filesPageRequestRef = useRef(0);
  const loadingMoreFilesRef = useRef(false);
  const detailRef = useRef<ClipboardDetailData | null>(detail);
  detailRef.current = detail;
  const imageOcrRequestRef = useRef(0);
  const {
    paletteRecord,
    paletteCacheRef,
    clearFileTextPreviewCache,
    getFileTextPreviewCache,
    putFileTextPreviewCache,
    clearSmartTabCache,
    deleteSmartTabCacheForRecord,
    deleteSmartTabCacheByTabKeys,
    getOrComputeSmartTab,
    getOrComputeDetailAnalysis,
    getPaletteCache,
    putPaletteCache,
    clearDetailCache,
    detailCacheGet,
    deleteDetailCache,
    cachePut,
    invalidateRecordCaches,
    pruneExpiredTransientCaches,
    clearTransientDetailCaches,
    clearAllDetailCaches,
  } = useDetailRecordCaches((recordId) => {
    setFileTextPreviewError((prev) => (prev?.recordId === recordId ? null : prev));
    invalidateLinkPreviewRecordRef.current(recordId);
  });
  const retainedActionsRef = useRef<{
    openTargetKind: TextOpenTargetKind | null;
    showTranslate: boolean;
  } | null>(null);
  const paletteTimerRef = useRef<number | null>(null);
  const prevDetailIdRef = useRef<string | null>(null);
  const lastDetailSwitchAtRef = useRef(0);
  const detailImageLoadDelayRef = useRef(0);
  const rapidSwitchStreakRef = useRef(0);
  if (!active || !id) {
    prevDetailIdRef.current = null;
    lastDetailSwitchAtRef.current = 0;
    detailImageLoadDelayRef.current = 0;
    rapidSwitchStreakRef.current = 0;
  } else if (prevDetailIdRef.current !== id) {
    const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
    const elapsed = prevDetailIdRef.current !== null ? now - lastDetailSwitchAtRef.current : Infinity;
    const rapid = elapsed < RAPID_SWITCH_THRESHOLD_MS;
    detailImageLoadDelayRef.current = rapid ? RAPID_IMAGE_LOAD_DELAY_MS : 0;
    rapidSwitchStreakRef.current = rapid ? rapidSwitchStreakRef.current + 1 : 0;
    prevDetailIdRef.current = id;
    lastDetailSwitchAtRef.current = now;
  }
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
  const lastSessionRef = useRef<number | undefined>(undefined);
  useEffect(() => {
    const sessionChanged = lastSessionRef.current !== snapshot.window.recordsSession;
    lastSessionRef.current = snapshot.window.recordsSession;
    if (!active || sessionChanged) {
      setEditing(null);
      setConfirmDelete(false);
      setPickingBookmark(false);
      setCreatingBookmark(null);
      returnFocusAction.current = null;
    }
    if (sessionChanged) {
      clearTransientDetailCaches();
    }
    if (!visuallyOpen || sessionChanged) {
      resetDetailPreviewState();
      setFileTextPreviewError(null);
    }
  }, [active, visuallyOpen, snapshot.window.recordsSession]);
  const activeDetailIdRef = useRef<string | null>(id);
  activeDetailIdRef.current = id;
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => {
      pruneExpiredLinkPreviewCaches();
      pruneExpiredTransientCaches(activeDetailIdRef.current);
    }, 5 * 60 * 1000);
    return () => { window.clearInterval(timer); };
  }, [active]);
  const invalidateEmbeddedLinkPreviews = () => {
    linkPreviewEpochRef.current += 1;
    setDetail((prev) => (prev?.linkPreview ? { ...prev, linkPreview: undefined } : prev));
  };
  useEffect(() => {
    if (linkPreviewEnabled) return;
    clearDetailCache();
    invalidateEmbeddedLinkPreviews();
  }, [linkPreviewEnabled]);
  useEffect(() => {
    if (cacheClearEpoch === undefined) return;
    if (cacheClearEpoch === 0) {
      lastExternalCacheClearEpoch = 0;
      return;
    }
    if (lastExternalCacheClearEpoch === cacheClearEpoch) return;
    lastExternalCacheClearEpoch = cacheClearEpoch;
    clearAllDetailCaches();
    invalidateEmbeddedLinkPreviews();
    imageOcrRequestRef.current += 1;
    setImageOcr(null);
    invalidateLinkPreviewEpochRef.current();
  }, [cacheClearEpoch]);
  useEffect(() => {
    if (!native || cacheClearEpoch !== undefined) return;
    let disposed = false;
    const subscription = listen('clipboard_cache_cleared', () => {
      if (disposed) return;
      clearAllDetailCaches();
      invalidateEmbeddedLinkPreviews();
      imageOcrRequestRef.current += 1;
      setImageOcr(null);
      invalidateLinkPreviewEpochRef.current();
    });
    return () => {
      disposed = true;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native, cacheClearEpoch]);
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
    if (!snapshot.window.clipboardVisible || !native) {
      changedListenerReady.current = null;
      subFailed.current = false;
      return;
    }
    let disposed = false;
    subFailed.current = false;
    const subscription = listen<ClipboardChangedPayload>('clipboard_changed', ({ payload }) => {
      if (disposed) return;
      const payloadObj = typeof payload === 'object' && payload !== null ? payload : null;
      const changedIds = extractChangedRecordIds(payload);
      const immediate = Boolean(payloadObj?.immediate);
      const deleted = Boolean(payloadObj?.deleted);
      const currentId = activeIdRef.current;
      if (changedIds.length > 0) {
        for (const changedId of changedIds) {
          invalidateRecordCaches(changedId);
        }
        if (activeRef.current && !deleted && currentId && changedIds.includes(currentId)) {
          void loadDetailRef.current?.(true);
        }
      } else if (immediate) {
        clearDetailCache();
        clearFileTextPreviewCache();
        clearSmartTabCache();
        paletteCacheRef.current.clear();
        paletteRecord.current = null;
        setFileTextPreviewError(null);
        invalidateEmbeddedLinkPreviews();
        invalidateLinkPreviewEpochRef.current();
        if (activeRef.current) void loadDetailRef.current?.(true);
      } else if (currentId) {
        invalidateRecordCaches(currentId);
        if (activeRef.current) void loadDetailRef.current?.(true);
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
  }, [snapshot.window.clipboardVisible, native, subAttempt]);
  useEffect(() => {
    if (!snapshot.window.clipboardVisible) return;
    const onLocalFileStatus = (event: Event) => {
      const detail = (event as CustomEvent<ClipboardFileStatusDetail | undefined>).detail;
      if (!detail || detail.source === 'detail' || typeof detail.recordId !== 'string') return;
      invalidateRecordCaches(detail.recordId);
      if (activeRef.current && detail.recordId === activeIdRef.current) {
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
      if (activeRef.current && payload === activeIdRef.current) {
        void loadDetailRef.current?.(true);
      }
    });
    return () => {
      disposed = true;
      window.removeEventListener(CLIPBOARD_FILE_STATUS_EVENT, onLocalFileStatus);
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [snapshot.window.clipboardVisible, native]);
  const lastLoadedRecordRef = useRef<string | null>(null);
  const wasInactiveRef = useRef(false);
  useEffect(() => {
    const clearPaletteTimer = () => {
      if (paletteTimerRef.current !== null) {
        window.clearTimeout(paletteTimerRef.current);
        paletteTimerRef.current = null;
        // Clear pending extraction key so mid-collapse reversal can re-extract cleanly.
        paletteRecord.current = null;
      }
    };
    const cancelInFlightRequests = () => {
      ++operation.current;
      processing.current = false;
      enlargingRef.current = false;
      fileTextPreviewRequestRef.current += 1;
      fileTextPreviewLoadingRef.current = false;
      filesPageRequestRef.current += 1;
      loadingMoreFilesRef.current = false;
      imageOcrRequestRef.current += 1;
    };
    const resetTransientActions = () => {
      setBusy(false);
      setEnlarging(false);
      setConfirmDelete(false);
      setPickingBookmark(false);
      setCreatingBookmark(null);
    };
    const resetRecordViewState = () => {
      setImageViewMode('image');
      setImageOcr(null);
      setImageDataPreviewOpen(false);
      resetSmartTextViewModes();
      resetFileTextPreviewState();
      setExtraFiles(null);
      setLoadingMoreFiles(false);
      setLoadMoreFilesError(false);
      setQrCodes([]);
      setOpenTargetKind(null);
      setLocalImageFailed(false);
    };
    const clearLoadedDetail = () => {
      paletteRecord.current = null;
      previewImgRef.current = null;
      clearPaletteTimer();
      lastLoadedRecordRef.current = null;
      loadDetailRef.current = null;
      setDetail(null);
      setLoading(false);
      setImagePalette([]);
    };

    if (!visuallyOpen) {
      wasInactiveRef.current = true;
      cancelInFlightRequests();
      resetTransientActions();
      setFailed(null);
      resetRecordViewState();
      clearLoadedDetail();
      return;
    }
    if (!active) {
      // Preserve the rendered content, toolbar buttons, and view state throughout the
      // collapse animation (matching Maccy SlideoutState.closing) until rightExtent settles to 0.
      wasInactiveRef.current = true;
      cancelInFlightRequests();
      clearPaletteTimer();
      loadDetailRef.current = null;
      resetTransientActions();
      setLoading(false);
      setFileTextPreviewLoading(false);
      setLoadingMoreFiles(false);
      return;
    }
    ++operation.current;
    processing.current = false;
    enlargingRef.current = false;
    resetTransientActions();
    setFailed(null);
    if (!native || !id) {
      cancelInFlightRequests();
      resetRecordViewState();
      clearLoadedDetail();
      return;
    }
    const resumingSameVisibleRecord = lastLoadedRecordRef.current === id && detailRef.current?.id === id && attempt === 0;
    const reopenedFromInactive = wasInactiveRef.current;
    wasInactiveRef.current = false;
    if (!resumingSameVisibleRecord) {
      fileTextPreviewRequestRef.current += 1;
      fileTextPreviewLoadingRef.current = false;
      filesPageRequestRef.current += 1;
      loadingMoreFilesRef.current = false;
      imageOcrRequestRef.current += 1;
      resetRecordViewState();
      list.current?.scrollTo(0, 0);
    } else if (imageOcrRef.current?.recordId === id && imageOcrRef.current.status === 'loading') {
      // Collapse cancelled the in-flight OCR request; re-dispatch on mid-collapse reversal
      // so the text tab never remains stuck in loading state.
      if (imageViewModeRef.current === 'text') {
        requestImageOcrRef.current?.(id, detailRef.current?.kind);
      } else {
        setImageOcr(null);
      }
    }
    lastLoadedRecordRef.current = id;
    const cached = attempt === 0 && !subFailed.current ? detailCacheGet(id) : undefined;
    const initialPaletteKey = resolvePaletteCacheKey(id, resolveLocalImageVersion(cached));
    if (previewImgRef.current && previewImgRef.current.key !== initialPaletteKey) {
      previewImgRef.current = null;
    }
    const cachedPalette = imagePaletteEnabled ? getPaletteCache(initialPaletteKey) : undefined;
    if (cachedPalette) {
      clearPaletteTimer();
      paletteRecord.current = initialPaletteKey;
      setImagePalette(cachedPalette);
    } else if (paletteRecord.current !== initialPaletteKey) {
      clearPaletteTimer();
      paletteRecord.current = null;
      setImagePalette([]);
    }
    let disposed = false;
    let request = 0;
    let revalidateTimer: number | null = null;
    const load = async (silent = false) => {
      if (disposed) return;
      const current = ++request;
      if (!silent) {
        setLoading(true);
        setFailed(null);
      }
      try {
        const lpEpoch = linkPreviewEpochRef.current;
        const rawValue = await invoke<ClipboardDetailData>('clipboard_record_detail', { recordId: id, forPreview: true });
        if (!disposed && current === request) {
          const value = rawValue.linkPreview && (lpEpoch !== linkPreviewEpochRef.current || !linkPreviewEnabledRef.current)
            ? { ...rawValue, linkPreview: undefined }
            : rawValue;
          cachePut(value);
          const prev = detailRef.current;
          if (!prev || prev.id !== value.id || !sameFileEntries(prev.files, value.files) || prev.filesTotalCount !== value.filesTotalCount) {
            filesPageRequestRef.current += 1;
            loadingMoreFilesRef.current = false;
            setExtraFiles(null);
            setLoadingMoreFiles(false);
            setLoadMoreFilesError(false);
          }
          const nextPaletteKey = resolvePaletteCacheKey(value.id, resolveLocalImageVersion(value));
          setDetail((existing) => {
            if (existing && sameDetail(existing, value)) return existing;
            if (existing && existing.id === value.id) {
              const prevPaletteKey = resolvePaletteCacheKey(existing.id, resolveLocalImageVersion(existing));
              if (existing.kind !== value.kind || existing.size !== value.size || prevPaletteKey !== nextPaletteKey) {
                paletteCacheRef.current.delete(prevPaletteKey);
                if (paletteRecord.current === prevPaletteKey || paletteRecord.current === value.id) {
                  paletteRecord.current = null;
                }
              }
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
    const ready = changedListenerReady.current ?? Promise.resolve();
    if (cached) {
      const shouldRevalidateOnOpen = reopenedFromInactive && !resumingSameVisibleRecord;
      setDetail(cached);
      setLoading(false);
      if (cached.kind === 'files' || shouldRevalidateOnOpen) {
        if (cached.kind === 'files' && !shouldRevalidateOnOpen && detailImageLoadDelayRef.current > 0 && rapidSwitchStreakRef.current >= 3) {
          revalidateTimer = window.setTimeout(() => {
            revalidateTimer = null;
            if (!disposed) {
              void ready.then(() => load(true)).catch(() => {});
            }
          }, 100);
        } else {
          void ready.then(() => load(true)).catch(() => {});
        }
      } else {
        void ready.catch(() => {
          if (!disposed) void load(true);
        });
      }
    } else {
      setLoading(true);
      void ready.then(() => load(false)).catch(() => { if (!disposed) { setDetail(null); setFailed('retry'); setLoading(false); } });
    }
    return () => {
      disposed = true;
      if (revalidateTimer !== null) window.clearTimeout(revalidateTimer);
      if (loadDetailRef.current === load) loadDetailRef.current = null;
      ++operation.current;
    };
  }, [id, active, visuallyOpen, native, snapshot.window.recordsSession, attempt]);
  const cachedForId = active && native && id && attempt === 0 && !subFailed.current ? detailCacheGet(id) ?? null : null;
  const activeCurrent = active && !failed ? (detail?.id === id ? detail : cachedForId) : null;
  const lastActiveCurrentRef = useRef<ClipboardDetailData | null>(null);
  if (active) {
    lastActiveCurrentRef.current = activeCurrent;
  } else if (!visuallyOpen) {
    lastActiveCurrentRef.current = null;
  }
  const current = active ? activeCurrent : (isClosing ? lastActiveCurrentRef.current : null);
  const shown = active && !failed ? (activeCurrent ?? detail) : (isClosing ? lastActiveCurrentRef.current : null);
  const localImageVersion = resolveLocalImageVersion(current);
  const paletteCacheKey = current ? resolvePaletteCacheKey(current.id, localImageVersion) : null;
  const paletteCacheKeyRef = useRef<string | null>(paletteCacheKey);
  paletteCacheKeyRef.current = paletteCacheKey;
  useEffect(() => {
    setLocalImageFailed(false);
    if (previewImgRef.current && previewImgRef.current.key !== paletteCacheKeyRef.current) {
      previewImgRef.current = null;
    }
  }, [localImageVersion]);
  useEffect(() => {
    const cancelPendingPalette = () => {
      if (paletteTimerRef.current !== null) {
        window.clearTimeout(paletteTimerRef.current);
        paletteTimerRef.current = null;
      }
    };
    if (!imagePaletteEnabled || !paletteCacheKey) {
      cancelPendingPalette();
      paletteRecord.current = null;
      setImagePalette([]);
      return;
    }
    const cachedPalette = getPaletteCache(paletteCacheKey);
    if (cachedPalette && cachedPalette.length > 0) {
      cancelPendingPalette();
      paletteRecord.current = paletteCacheKey;
      setImagePalette(cachedPalette);
    } else if (current?.kind === 'image' && Array.isArray(current.imagePalette) && current.imagePalette.length > 0) {
      cancelPendingPalette();
      putPaletteCache(paletteCacheKey, current.imagePalette);
      paletteRecord.current = paletteCacheKey;
      setImagePalette(current.imagePalette);
    } else if (paletteRecord.current !== paletteCacheKey) {
      cancelPendingPalette();
      paletteRecord.current = null;
      setImagePalette([]);
    }
  }, [paletteCacheKey, imagePaletteEnabled, current?.kind, current?.imagePalette]);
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
  const detailAnalysisConfigKey = useMemo(
    () => `${snapshot.capabilities.platform}:${smartViewsSignature(smartViews)}`,
    [snapshot.capabilities.platform, smartViews],
  );
  const detailAnalysisInputsRef = useRef({ smartViews, platform: snapshot.capabilities.platform });
  detailAnalysisInputsRef.current = { smartViews, platform: snapshot.capabilities.platform };
  const { recognized: recognizedText, smart } = useMemo(
    () => (current?.kind === 'text'
      ? getOrComputeDetailAnalysis(
        current.id,
        detailAnalysisConfigKey,
        current.text,
        () => analyzeDetailText(
          current.text,
          detailAnalysisInputsRef.current.smartViews,
          detailAnalysisInputsRef.current.platform,
        ),
      )
      : { recognized: null, smart: null }),
    [current?.id, current?.kind, current?.text, detailAnalysisConfigKey],
  );
  const recognizedSubtype: ClipboardTextSubtype | null =
    recognizedText?.match.kind === 'link'
    || recognizedText?.match.kind === 'email'
    || recognizedText?.match.kind === 'color'
      ? recognizedText.match.kind
      : null;
  const effectiveTextSubtype: ClipboardTextSubtype | null = current?.kind === 'text'
    ? (current.textSubtype ?? recognizedSubtype)
    : null;
  const isLinkRecord = current?.kind === 'text' && effectiveTextSubtype === 'link';
  const isHttpLinkRecord = isLinkRecord
    && (recognizedText?.match.kind === 'link' ? recognizedText.match.httpPreviewable : true);
  const structuredFormatKind = current?.kind === 'text' && (smart?.kind === 'json' || smart?.kind === 'xml') ? smart.kind : null;
  const canSwitchJsonView = structuredFormatKind !== null;
  const requestedJsonMode = canSwitchJsonView ? jsonViewMode : 'raw';
  const derivedJsonText = useMemo(
    () => (canSwitchJsonView && current && structuredFormatKind && requestedJsonMode !== 'raw'
      ? getOrComputeSmartTab(
        current.id,
        `${structuredFormatKind}:${requestedJsonMode}`,
        current.text,
        () => (structuredFormatKind === 'xml'
          ? formatSmartXml(current.text, requestedJsonMode)
          : formatSmartJson(current.text, requestedJsonMode)),
      )
      : null),
    [canSwitchJsonView, structuredFormatKind, current?.id, current?.text, requestedJsonMode],
  );
  const activeJsonMode = derivedJsonText === null ? 'raw' : requestedJsonMode;
  const canSwitchMarkdownView = Boolean(current?.kind === 'text' && smart?.kind === 'markdown');
  const activeMarkdownMode = canSwitchMarkdownView ? markdownViewMode : 'raw';
  const showingMarkdownPreview = canSwitchMarkdownView && activeMarkdownMode === 'preview';
  const markdownPreview = useMemo(() => {
    if (!showingMarkdownPreview || !current) return null;
    return getOrComputeSmartTab(current.id, 'markdown', current.text, () => {
      const blocks = parseMarkdownBlocks(current.text);
      return { blocks, plainText: markdownToPlainText(blocks) };
    });
  }, [showingMarkdownPreview, current?.id, current?.text]);
  const canSwitchTableView = Boolean(current?.kind === 'text' && smart?.kind === 'table');
  const activeTableMode = canSwitchTableView ? tableViewMode : 'raw';
  const showingTablePreview = canSwitchTableView && activeTableMode === 'table';
  const tablePreview = useMemo(() => {
    if (!showingTablePreview || !current || smart?.kind !== 'table') return null;
    return getOrComputeSmartTab(current.id, 'table', current.text, () => parseTableData(current.text, smart.format));
  }, [showingTablePreview, current?.id, current?.text, smart]);
  const canSwitchCurlView = Boolean(current?.kind === 'text' && smart?.kind === 'curl');
  const activeCurlMode = canSwitchCurlView ? curlViewMode : 'raw';
  const showingCurlPreview = canSwitchCurlView && activeCurlMode === 'request';
  const curlPreview = useMemo(() => {
    if (!showingCurlPreview || !current) return null;
    return getOrComputeSmartTab(current.id, 'curl', current.text, () => parseCurlRequest(current.text));
  }, [showingCurlPreview, current?.id, current?.text]);
  const canSwitchUrlView = Boolean(current?.kind === 'text' && smart?.kind === 'url');
  const activeUrlMode = canSwitchUrlView ? urlViewMode : 'raw';
  const showingUrlParamsPreview = canSwitchUrlView && activeUrlMode === 'params';
  const urlParamsPreview = useMemo(() => {
    if (!showingUrlParamsPreview || !current) return null;
    return getOrComputeSmartTab(current.id, 'url', current.text, () => parseUrlQueryParams(current.text));
  }, [showingUrlParamsPreview, current?.id, current?.text]);
  const displayedText = derivedJsonText ?? current?.text ?? '';
  const displayedRecognizedText = recognizedText;
  const canPreviewImageData = Boolean(current?.kind === 'text' && smart?.kind === 'imageData');
  const showingImageDataPreview = canPreviewImageData && imageDataPreviewOpen;
  const imageDataSrc = useMemo(
    () => (showingImageDataPreview && current
      ? getOrComputeSmartTab(current.id, 'imageData', current.text, () => buildSmartImageDataSrc(current.text))
      : null),
    [showingImageDataPreview, current?.id, current?.text],
  );
  const retainingFilePreviewError = Boolean(
    fileTextPreviewOpen
    && fileTextPreviewError
    && fileTextPreviewError.recordId === current?.id,
  );
  const singleTextFileKey = current?.kind === 'files'
    && !singleImage
    && current.files.length === 1
    && !current.files[0].isDir
    && ((current.files[0].exists && Boolean(current.files[0].textPreviewable)) || retainingFilePreviewError)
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
    if (!canSwitchMarkdownView) setMarkdownViewMode('raw');
    if (!canSwitchTableView) setTableViewMode('raw');
    if (!canSwitchCurlView) setCurlViewMode('raw');
    if (!canSwitchUrlView) setUrlViewMode('raw');
  }, [canPreviewImageData, canPreviewFileText, canSwitchJsonView, canSwitchMarkdownView, canSwitchTableView, canSwitchCurlView, canSwitchUrlView]);
  useEffect(() => {
    if (!visuallyOpen || !native || !current || current.kind !== 'text' || !snapshot.capabilities.clipboardOpenTarget) { setOpenTargetKind(null); return; }
    if (current.openTargetKind !== undefined) {
      setOpenTargetKind(normalizeTextOpenTargetKind(current.openTargetKind));
      return;
    }
    if (!active) return;
    let disposed = false;
    void clipboardOpenTarget(current.id, false)
      .then((kind) => { if (!disposed) setOpenTargetKind(normalizeTextOpenTargetKind(kind)); })
      .catch(() => { if (!disposed) setOpenTargetKind(null); });
    return () => { disposed = true; };
  }, [active, visuallyOpen, native, current?.id, current?.kind, current?.text, current?.openTargetKind, snapshot.capabilities.clipboardOpenTarget]);
  useEffect(() => {
    if (!filePreviewEnabled) {
      clearFileTextPreviewCache();
    }
  }, [filePreviewEnabled]);
  useEffect(() => {
    const disabled: string[] = [];
    if (!jsonSmartViewEnabled) disabled.push('json:pretty', 'json:minified', 'xml:pretty', 'xml:minified');
    if (!markdownSmartViewEnabled) disabled.push('markdown');
    if (!tableSmartViewEnabled) disabled.push('table');
    if (!curlSmartViewEnabled) disabled.push('curl');
    if (!urlParamsSmartViewEnabled) disabled.push('url');
    if (!inlineImageSmartViewEnabled) disabled.push('imageData');
    if (disabled.length > 0) {
      deleteSmartTabCacheByTabKeys(disabled);
    }
  }, [
    jsonSmartViewEnabled,
    markdownSmartViewEnabled,
    tableSmartViewEnabled,
    curlSmartViewEnabled,
    urlParamsSmartViewEnabled,
    inlineImageSmartViewEnabled,
  ]);
  useEffect(() => {
    if (!imagePaletteEnabled) {
      paletteCacheRef.current.clear();
      releaseImagePaletteCanvas();
    }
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
    if (!visuallyOpen || !native || !imageQrEnabled || !current || current.kind !== 'image' || !snapshot.capabilities.imageOcr) { setQrCodes([]); return; }
    if (!active) return;
    let disposed = false;
    const timer = window.setTimeout(() => {
      void invoke<string[]>('clipboard_image_qr_codes', { recordId: current.id })
        .then((codes) => { if (!disposed) setQrCodes(Array.isArray(codes) ? codes : []); })
        .catch(() => { if (!disposed) setQrCodes([]); });
    }, QR_PREVIEW_DWELL_MS);
    return () => { disposed = true; window.clearTimeout(timer); };
  }, [active, visuallyOpen, native, imageQrEnabled, current?.id, current?.kind, snapshot.capabilities.imageOcr, snapshot.window.recordsSession]);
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
      if (operation.current === revision) emitPortableFeedback('opened');
      return operation.current === revision;
    } catch (error) {
      const fileFeedback = resolveClipboardFileErrorFeedback(error);
      if (fileFeedback) {
        handleFileMissing(targetRecordId);
        if (operation.current === revision) emitPortableFeedback(fileFeedback);
      } else if (operation.current === revision) {
        emitPortableFeedback('actionFailed');
      }
      return false;
    }
  }
  function openCurrentTarget(): Promise<boolean> {
    return executeOpenTarget();
  }
  const copyDerivedTextCtxRef = useRef({
    native,
    hasCurrent: Boolean(current),
    clipboardWrite: snapshot.capabilities.clipboardWrite,
    nativeHistory: snapshot.capabilities.nativeHistory,
  });
  copyDerivedTextCtxRef.current = {
    native,
    hasCurrent: Boolean(current),
    clipboardWrite: snapshot.capabilities.clipboardWrite,
    nativeHistory: snapshot.capabilities.nativeHistory,
  };
  const emitPortableFeedback = (kind: ClipboardFeedbackKind) => {
    if (!snapshot.capabilities.nativeHistory) dispatchLocalClipboardFeedback(kind);
  };
  const emitDetailFeedback = (kind: ClipboardFeedbackKind) => {
    if (!snapshot.capabilities.nativeHistory) {
      dispatchLocalClipboardFeedback(kind);
    } else if (native) {
      void invoke('clipboard_feedback_emit', { kind }).catch(() => {});
    }
  };
  const emitDetailFeedbackRef = useRef(emitDetailFeedback);
  emitDetailFeedbackRef.current = emitDetailFeedback;
  const copyDerivedText = useCallback(async (text: string, sourceRecordId?: string, feedbackKind?: ClipboardFeedbackKind) => {
    const ctx = copyDerivedTextCtxRef.current;
    if (!ctx.native || !ctx.hasCurrent || !ctx.clipboardWrite) return false;
    const revision = operation.current;
    try {
      await invoke('clipboard_text_copy', sourceRecordId ? { text, sourceRecordId } : { text });
      if (feedbackKind && operation.current === revision) emitDetailFeedbackRef.current(feedbackKind);
      return operation.current === revision;
    } catch {
      if (operation.current === revision) emitDetailFeedbackRef.current('copyFailed');
      return false;
    }
  }, []);
  async function copyCurrentRecord(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    const recordId = current.id;
    try {
      const result = await invoke<ClipboardResult>('clipboard_record_copy', { recordId });
      const feedbackKind = resolveCopyFeedbackKind(result);
      if (feedbackKind === 'copyFileMissing' || feedbackKind === 'copyFileDenied') handleFileMissing(recordId);
      if (feedbackKind && operation.current === revision) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.copyStatus === 'current';
    } catch {
      if (operation.current === revision) emitPortableFeedback('copyFailed');
      return false;
    }
  }
  async function pasteCurrentRecord(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.autoPaste || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    const recordId = current.id;
    try {
      const result = await invoke<ClipboardResult>('clipboard_record_use', { recordId, action: 'paste' });
      if (result.code === 'clipboard_file_missing' || result.code === 'clipboard_file_denied') handleFileMissing(recordId);
      const feedbackKind = resolvePasteFeedbackKind(result, Boolean(snapshot.window.clipboardPinned));
      if (feedbackKind && operation.current === revision) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      if (operation.current === revision) emitPortableFeedback('pasteFailed');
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
      if (feedbackKind && operation.current === revision) {
        if (snapshot.capabilities.nativeHistory && result.status === 'dispatched' && successFeedbackKind !== 'pasted') {
          emitDetailFeedback(successFeedbackKind);
        } else {
          emitPortableFeedback(feedbackKind);
        }
      }
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      if (operation.current === revision) emitPortableFeedback('pasteFailed');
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
      if (feedbackKind === 'copyFileMissing' || feedbackKind === 'copyFileDenied') handleFileMissing(recordId);
      if (feedbackKind && operation.current === revision) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.copyStatus === 'current';
    } catch {
      if (operation.current === revision) emitPortableFeedback('copyFailed');
      return false;
    }
  }
  async function pasteFileContent(): Promise<boolean> {
    if (!native || !current || snapshot.storageError || !snapshot.capabilities.autoPaste || !snapshot.capabilities.clipboardWrite) return false;
    const revision = operation.current;
    const recordId = current.id;
    try {
      const result = await invoke<ClipboardResult>('clipboard_file_text_paste', { recordId });
      if (result.code === 'clipboard_file_missing' || result.code === 'clipboard_file_denied') handleFileMissing(recordId);
      const feedbackKind = resolvePasteFeedbackKind(result, Boolean(snapshot.window.clipboardPinned), 'pastedFileContent');
      if (feedbackKind && operation.current === revision) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      if (operation.current === revision) emitPortableFeedback('pasteFailed');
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
      if (feedbackKind && operation.current === revision) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.copyStatus === 'current';
    } catch {
      if (operation.current === revision) emitDetailFeedback('previewUnavailable');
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
      if (feedbackKind && operation.current === revision) emitPortableFeedback(feedbackKind);
      return operation.current === revision && result.status === 'dispatched';
    } catch {
      if (operation.current === revision) emitDetailFeedback('previewUnavailable');
      return false;
    }
  }
  const openQrUrlCtxRef = useRef({
    native,
    clipboardOpenTarget: snapshot.capabilities.clipboardOpenTarget,
  });
  openQrUrlCtxRef.current = {
    native,
    clipboardOpenTarget: snapshot.capabilities.clipboardOpenTarget,
  };
  const emitPortableFeedbackRef = useRef(emitPortableFeedback);
  emitPortableFeedbackRef.current = emitPortableFeedback;
  const openQrUrl = useCallback(async (url: string): Promise<boolean> => {
    const ctx = openQrUrlCtxRef.current;
    if (!ctx.native || !ctx.clipboardOpenTarget) return false;
    const revision = operation.current;
    try {
      await invoke('clipboard_open_url', { url });
      if (operation.current === revision) emitPortableFeedbackRef.current('opened');
      return operation.current === revision;
    } catch {
      if (operation.current === revision) emitPortableFeedbackRef.current('actionFailed');
      return false;
    }
  }, []);
  async function runEnlarge(task: (revision: number) => Promise<void>): Promise<boolean> {
    if (!native || !current || loading || enlargingRef.current || !hasEnlargedPreview(snapshot.capabilities)) return false;
    const revision = operation.current;
    const targetRecordId = current.id;
    enlargingRef.current = true;
    setEnlarging(true);
    try {
      await task(revision);
      return operation.current === revision;
    } catch (error) {
      if (operation.current === revision) {
        const fileFeedback = resolveClipboardFileErrorFeedback(error);
        if (fileFeedback) {
          handleFileMissing(targetRecordId);
          emitDetailFeedback(fileFeedback);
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
    const wasFavorite = resolveRecordBookmarkIds(current, snapshot.bookmarkGroups).length > 0;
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
      if (!process && operation.current === revision) emitPortableFeedback('actionFailed');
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
    if (shouldConfirmRecordDelete(current.isPinned)) setConfirmDelete(true);
    else void action('delete');
  }
  async function setRecordBookmarks(targetBookmarkIds: string[], skipGroupFilter = false): Promise<boolean> {
    if (!current || loading) return false;
    const revision = operation.current;
    const targetRecordId = current.id;
    const normalizedIds = resolveRecordBookmarkIds(
      { bookmarkIds: targetBookmarkIds },
      skipGroupFilter ? undefined : snapshot.bookmarkGroups,
    );
    try {
      await invoke('clipboard_record_update', { recordId: targetRecordId, action: 'bookmark', bookmarkIds: normalizedIds });
      emitPortableFeedback(normalizedIds.length > 0 ? 'bookmarked' : 'unbookmarked');
      return operation.current === revision;
    } catch {
      if (operation.current === revision) emitPortableFeedback('actionFailed');
      return false;
    }
  }
  function triggerBookmark(): Promise<boolean> | boolean {
    const groups = snapshot.bookmarkGroups;
    if (!current || loading) return false;
    if (groups.length === 0) {
      setConfirmDelete(false);
      setPickingBookmark(false);
      setCreatingBookmark({ draftBookmarkIds: [] });
      return false;
    }
    if (groups.length === 1) {
      const only = groups[0];
      return setRecordBookmarks(resolveRecordBookmarkIds(current, groups).includes(only.id) ? [] : [only.id]);
    }
    setConfirmDelete(false);
    setCreatingBookmark(null);
    setPickingBookmark(true);
    return false;
  }
  const localModalOpen = editing !== null || confirmDelete || pickingBookmark || creatingBookmark !== null;
  useLayoutEffect(() => {
    // Cross-platform: on single-webview Windows (embedded detail), clear Ctrl quick-paste badges
    // synchronously whenever a detail modal mounts (including toolbar clicks) before records_editor_set echoes back.
    if (embedded && localModalOpen) dispatchClearClipboardCommandHints();
  }, [embedded, localModalOpen]);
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
        const nextIdx = (JSON_VIEW_TABS.indexOf(requestedJsonMode) + 1) % JSON_VIEW_TABS.length;
        setJsonViewMode(JSON_VIEW_TABS[nextIdx]);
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
    if (event.isComposing || event.keyCode === 229) return;
    const direction = detailPageScrollDirection(event);
    if (!direction || isDetailPageScrollBound(event, snapshot)) return;
    if (detailActionBlocked) return;
    if (document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR)) return;
    const target = event.target;
    const fromPage = target === document.body || target === document.documentElement || target === document || target === window;
    if (!fromPage) return;
    if (!translateActive && (!current || loading)) return;
    event.preventDefault();
    scrollDetail(direction);
  });
  useEffect(() => {
    if (!active || !snapshot.capabilities.nativeHistory) return;
    window.addEventListener('keydown', handleNativeDetailWindowKey);
    return () => window.removeEventListener('keydown', handleNativeDetailWindowKey);
  }, [active, snapshot.capabilities.nativeHistory]);
  useClipboardEscape({
    active: active && !embedded,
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
  const lastVisualTranslateRef = useRef(false);
  const lastVisualTranslateRecordIdRef = useRef<string | null>(null);
  if (active) {
    lastVisualTranslateRef.current = translateActive;
    lastVisualTranslateRecordIdRef.current = translateActive ? (id ?? null) : null;
  } else if (!visuallyOpen) {
    lastVisualTranslateRef.current = false;
    lastVisualTranslateRecordIdRef.current = null;
  }
  const renderTranslate = translateActive || (isClosing && lastVisualTranslateRef.current);
  const visualTranslateRecordId = translateActive
    ? (id ?? null)
    : (renderTranslate ? lastVisualTranslateRecordIdRef.current : null);
  const translateMountedRef = useRef(false);
  if (renderTranslate) translateMountedRef.current = true;
  const detailRevealRevision = snapshot.window.detailRevealRevision ?? 0;
  const lastSignaledRevealRevRef = useRef(0);
  const [translatePaintedRev, setTranslatePaintedRev] = useState(0);
  const handleTranslatePainted = useCallback(() => {
    if (detailRevealRevision > 0) {
      setTranslatePaintedRev(detailRevealRevision);
    }
  }, [detailRevealRevision]);
  const detailContentReady = translateActive
    ? translatePaintedRev === detailRevealRevision
    : (id === null || failed !== null || (current !== null && current.id === id));
  const shouldSignalDetailReady = native
    && active
    && detailRevealRevision > 0
    && lastSignaledRevealRevRef.current !== detailRevealRevision
    && detailContentReady;
  useLayoutEffect(() => {
    if (!shouldSignalDetailReady) return;
    const rev = detailRevealRevision;
    void panel.current?.offsetHeight;
    let cancelled = false;
    let raf1 = 0;
    let raf2 = 0;
    const notify = () => {
      if (cancelled || lastSignaledRevealRevRef.current === rev) return;
      lastSignaledRevealRevRef.current = rev;
      void invoke('clipboard_detail_ready', { revision: rev }).catch(() => {});
    };
    raf1 = window.requestAnimationFrame(() => {
      raf2 = window.requestAnimationFrame(notify);
    });
    const timer = window.setTimeout(notify, 24);
    return () => {
      cancelled = true;
      window.cancelAnimationFrame(raf1);
      window.cancelAnimationFrame(raf2);
      window.clearTimeout(timer);
    };
  }, [shouldSignalDetailReady, detailRevealRevision]);
  const invalidateTranslationRef = useRef<((recordId: string, text: string) => void) | null>(null);
  const [translateBusy, setTranslateBusy] = useState(false);
  const isSingleRasterImageFile = Boolean(
    current?.kind === 'files'
    && current.files.length === 1
    && (current.filesTotalCount ?? current.files.length) === 1
    && !current.files[0].isDir
    && current.files[0].isImage
    && !isSvgFilePath(current.files[0].path),
  );
  const canOcrCurrent = Boolean(
    snapshot.capabilities.imageOcr
    && (current?.kind === 'image'
      || (isSingleRasterImageFile && (current?.files[0]?.exists || Boolean(current?.ocrText?.trim())))),
  );
  const activeImageOcr = current && imageOcr?.recordId === current.id ? imageOcr : null;
  const ocrText = canOcrCurrent
    ? (current?.ocrText?.trim()
      ? current.ocrText
      : activeImageOcr?.status === 'ready'
        ? (activeImageOcr.text ?? '')
        : '')
    : '';
  const hasOcrText = Boolean(ocrText.trim());
  const showImageModeSwitch = canOcrCurrent;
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
  const imageOcrErrorKind = activeImageOcr?.errorKind ?? 'failed';
  const imageOcrErrorKey = IMAGE_OCR_ERROR_KEYS[imageOcrErrorKind];
  const requestImageOcr = (recordId: string, recordKind?: string) => {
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
      .catch((error) => {
        if (req !== imageOcrRequestRef.current || op !== operation.current) return;
        const errorKind = classifyImageOcrError(error);
        if ((errorKind === 'missing' || errorKind === 'denied') && recordKind === 'files') {
          handleFileMissing(recordId);
        }
        setImageOcr({ recordId, status: 'error', errorKind });
      });
  };
  requestImageOcrRef.current = requestImageOcr;
  const selectImageViewMode = (nextMode: 'image' | 'text') => {
    setImageViewMode(nextMode);
    if (nextMode !== 'text' || !current || !canOcrCurrent) return;
    if (current.ocrText?.trim() || current.imageIndexStatus === 'empty') return;
    if (activeImageOcr && (activeImageOcr.status === 'loading' || activeImageOcr.status === 'ready' || activeImageOcr.status === 'empty')) return;
    if (native) requestImageOcr(current.id, current.kind);
  };
  const canTranslate = current?.kind === 'text'
    ? Boolean(current.text.trim())
      && effectiveTextSubtype === null
      && isTranslatableTextKind(recognizedText?.match.kind)
    : showingImageText;
  useEffect(() => {
    if (current?.kind === 'text') invalidateTranslationRef.current?.(current.id, current.text);
  }, [current?.id, current?.kind, current?.text]);
  useEffect(() => {
    if (translateActive) resetDetailPreviewState();
  }, [translateActive]);
  useEffect(() => { list.current?.scrollTo(0, 0); }, [showingImageText, showingImageDataPreview, showingFileTextPreview, activeJsonMode, activeMarkdownMode, activeTableMode, activeCurlMode, activeUrlMode]);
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
  const hasMoreFiles = Boolean(current && displayedFiles.length < totalFilesCount && displayedFiles.length < MAX_DETAIL_DISPLAYED_FILES);
  const loadMoreFiles = async () => {
    if (!native || !current || !hasMoreFiles || loadingMoreFilesRef.current) return;
    const targetId = current.id;
    const offset = displayedFiles.length;
    const remainingBudget = MAX_DETAIL_DISPLAYED_FILES - offset;
    if (remainingBudget <= 0) return;
    const requestToken = ++filesPageRequestRef.current;
    const revision = operation.current;
    loadingMoreFilesRef.current = true;
    setLoadingMoreFiles(true);
    setLoadMoreFilesError(false);
    try {
      const page = await invoke<FileEntriesPagePayload>('clipboard_record_files_page', {
        recordId: targetId,
        offset,
        limit: Math.min(DETAIL_FILES_PAGE_SIZE, remainingBudget),
      });
      if (filesPageRequestRef.current !== requestToken || operation.current !== revision || activeIdRef.current !== targetId) return;
      if (page.entries.length > 0) {
        setExtraFiles((prev) => {
          const base = prev?.recordId === targetId ? prev.entries : [];
          if (current.files.length + base.length !== offset) return prev;
          const maxExtra = Math.max(0, MAX_DETAIL_DISPLAYED_FILES - current.files.length);
          const allowed = page.entries.slice(0, Math.max(0, maxExtra - base.length));
          if (allowed.length === 0) return prev;
          return { recordId: targetId, entries: [...base, ...allowed] };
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
  let activeDetailView: 'default' | 'ocr' | 'fileContent' | 'imageDataPreview' | 'jsonPretty' | 'jsonMinified' | 'xmlPretty' | 'xmlMinified' | 'markdownPreview' = 'default';
  if (inImageTextMode) activeDetailView = 'ocr';
  else if (inFileContentMode) activeDetailView = 'fileContent';
  else if (showingImageDataPreview) activeDetailView = 'imageDataPreview';
  else if (structuredFormatKind === 'json' && activeJsonMode === 'pretty') activeDetailView = 'jsonPretty';
  else if (structuredFormatKind === 'json' && activeJsonMode === 'minified') activeDetailView = 'jsonMinified';
  else if (structuredFormatKind === 'xml' && activeJsonMode === 'pretty') activeDetailView = 'xmlPretty';
  else if (structuredFormatKind === 'xml' && activeJsonMode === 'minified') activeDetailView = 'xmlMinified';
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
  const switchingCold = Boolean((loading || (active && id !== null && !failed)) && !current && shown !== null && !renderTranslate);
  if (!visuallyOpen || renderTranslate || failed || !shown) {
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
    const cached = getFileTextPreviewCache(cacheKey);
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
        const fileFeedback = resolveClipboardFileErrorFeedback(error);
        if (fileFeedback) {
          handleFileMissing(targetRecordId);
          setFileTextPreviewError({
            recordId: targetRecordId,
            key: targetKey,
            kind: fileFeedback === 'copyFileDenied' ? 'denied' : 'missing',
          });
          setFileTextPreviewOpen(true);
          emitDetailFeedback(fileFeedback);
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
    if (activeDetailView === 'xmlPretty' && derivedJsonText !== null && current) {
      return copyDerivedText(derivedJsonText, current.id, 'copiedXmlPretty');
    }
    if (activeDetailView === 'xmlMinified' && derivedJsonText !== null && current) {
      return copyDerivedText(derivedJsonText, current.id, 'copiedXmlMinified');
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
    if (activeDetailView === 'xmlPretty' && derivedJsonText !== null && current) {
      return pasteDerivedText(derivedJsonText, current.id, 'pastedXmlPretty');
    }
    if (activeDetailView === 'xmlMinified' && derivedJsonText !== null && current) {
      return pasteDerivedText(derivedJsonText, current.id, 'pastedXmlMinified');
    }
    if (activeDetailView === 'markdownPreview' && markdownPreview !== null && current) {
      return pasteDerivedText(markdownPreview.plainText, current.id, 'pastedPlainText');
    }
    return pasteCurrentRecord();
  };
  const showToolbarTranslate = switchingCold ? Boolean(retainedActions?.showTranslate) : Boolean(canTranslate);
  const {
    linkPreviewKey,
    activeLinkPreviewImage,
    activeLinkPreviewTitle,
    activeLinkPreviewFinalUrl,
    linkPreviewLoading,
    markLinkPreviewImageFailed,
    invalidateLinkPreviewRecord,
    invalidateLinkPreviewEpoch,
  } = useDetailLinkPreview({
    active: visuallyOpen,
    frozen: isClosing,
    native,
    linkPreviewEnabled,
    isHttpLinkRecord,
    currentId: current?.id ?? null,
    trimmedText: recognizedText?.trimmed ?? null,
    translateActive: renderTranslate,
    initialPreview: current?.linkPreview ?? null,
  });
  invalidateLinkPreviewRecordRef.current = invalidateLinkPreviewRecord;
  invalidateLinkPreviewEpochRef.current = invalidateLinkPreviewEpoch;
  const detailTypeLabel = resolveDetailTypeLabel(current, effectiveTextSubtype, t);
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
    <DetailModeTabs
      key={`${toolbarModeKey}:${modeKey}`}
      ariaLabel={ariaLabel}
      tabs={tabs}
      activeTab={activeTab}
      labels={labels}
      onSelect={onSelect}
    />
  );
  let toolbarMode: ReactNode = null;
  if (showImageModeSwitch) {
    toolbarMode = renderDetailModeTabs(
      'image',
      t('clipboardImageViewMode'),
      IMAGE_VIEW_TABS,
      inImageTextMode ? 'text' : 'image',
      { image: singleImage ? t('clipboardImage') : t('clipboardFile'), text: t('text') },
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
  } else if (canSwitchJsonView && structuredFormatKind) {
    toolbarMode = renderDetailModeTabs(
      structuredFormatKind,
      t(structuredFormatKind === 'xml' ? 'clipboardXmlViewMode' : 'clipboardJsonViewMode'),
      JSON_VIEW_TABS,
      activeJsonMode,
      { raw: t('clipboardDetailRawSource'), pretty: t('clipboardJsonPretty'), minified: t('clipboardJsonMinified') },
      setJsonViewMode,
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
  const ocrPreview = useMemo(() => {
    if (!showingImageText) return null;
    const { text: capped } = truncatePreviewByParagraphBytes(ocrText);
    return { text: capped, chunks: splitLargeDetailChunks(capped) };
  }, [showingImageText, ocrText]);
  const ocrCharacterCount = useMemo(
    () => (showingImageText ? countUnicodeScalars(ocrText) : null),
    [showingImageText, ocrText],
  );
  const derivedTextForCount = derivedJsonText ?? markdownPreview?.plainText ?? null;
  const derivedTextCharacterCount = useMemo(
    () => (derivedTextForCount !== null ? countUnicodeScalars(derivedTextForCount) : null),
    [derivedTextForCount],
  );
  const isCurrentLocalSvg = Boolean(
    current?.kind === 'files' && current.files.length === 1 && isSvgFilePath(current.files[0].path),
  );
  const triggerImagePaletteExtract = (cacheKey: string, img: HTMLImageElement) => {
    if (!imagePaletteEnabled) return;
    if (paletteRecord.current === cacheKey) return;
    paletteRecord.current = cacheKey;
    const cancelPendingPalette = () => {
      if (paletteTimerRef.current !== null) {
        window.clearTimeout(paletteTimerRef.current);
        paletteTimerRef.current = null;
      }
    };
    const cached = getPaletteCache(cacheKey);
    if (cached && cached.length > 0) {
      cancelPendingPalette();
      setImagePalette(cached);
      return;
    }
    if (
      current?.kind === 'image'
      && current.id === cacheKey
      && Array.isArray(current.imagePalette)
      && current.imagePalette.length > 0
    ) {
      cancelPendingPalette();
      putPaletteCache(cacheKey, current.imagePalette);
      setImagePalette(current.imagePalette);
      return;
    }
    const targetCacheKey = cacheKey;
    const persistRecordId = native && current?.kind === 'image' && current.id === cacheKey ? current.id : null;
    cancelPendingPalette();
    paletteTimerRef.current = window.setTimeout(() => {
      paletteTimerRef.current = null;
      if (paletteRecord.current !== targetCacheKey) return;
      const colors = extractImagePalette(img);
      if (colors.length > 0) {
        putPaletteCache(targetCacheKey, colors);
      }
      setImagePalette(colors);
      if (persistRecordId && colors.length > 0) {
        void invoke('clipboard_image_palette_set', { recordId: persistRecordId, palette: colors }).catch(() => {});
      }
    }, 0);
  };
  const triggerImagePaletteExtractRef = useRef(triggerImagePaletteExtract);
  triggerImagePaletteExtractRef.current = triggerImagePaletteExtract;
  const handlePreviewImageLoad = useCallback((img: HTMLImageElement) => {
    const cacheKey = paletteCacheKeyRef.current;
    previewImgRef.current = { key: cacheKey, img };
    if (cacheKey) triggerImagePaletteExtractRef.current(cacheKey, img);
  }, []);
  useEffect(() => {
    if (!active || !singleImage || !imagePaletteEnabled || !current || !paletteCacheKey) return;
    const loaded = previewImgRef.current;
    const img = loaded && loaded.key === paletteCacheKey ? loaded.img : null;
    if (img && img.complete && img.naturalWidth > 0) {
      triggerImagePaletteExtract(paletteCacheKey, img);
    }
  }, [active, singleImage, imagePaletteEnabled, current?.id, paletteCacheKey]);
  const triggerCurrentImageEnlarge = (): Promise<boolean> => {
    if (!current) return Promise.resolve(false);
    if (isCurrentLocalSvg) return enlargeLocalSvgImage(previewImgRef.current?.img ?? null, current.width, current.height);
    return enlargeRecordImage(current.id);
  };
  const triggerCurrentImageEnlargeRef = useRef(triggerCurrentImageEnlarge);
  triggerCurrentImageEnlargeRef.current = triggerCurrentImageEnlarge;
  const handleImageEnlarge = useCallback((): Promise<boolean> => triggerCurrentImageEnlargeRef.current(), []);
  const handleLocalImageError = useCallback(() => setLocalImageFailed(true), []);
  const openFileRef = useRef(openFile);
  openFileRef.current = openFile;
  const handleOpenFile = useCallback((index: number) => openFileRef.current(index), []);
  const loadMoreFilesRef = useRef(loadMoreFiles);
  loadMoreFilesRef.current = loadMoreFiles;
  const handleLoadMoreFiles = useCallback(() => { void loadMoreFilesRef.current(); }, []);
  const smartImageEnlargeCtxRef = useRef({ smart, imageDataSrc, enlargeSmartImage });
  smartImageEnlargeCtxRef.current = { smart, imageDataSrc, enlargeSmartImage };
  const handleSmartImageEnlarge = useCallback((img: HTMLImageElement | null) => {
    const ctx = smartImageEnlargeCtxRef.current;
    if (!ctx.smart || ctx.smart.kind !== 'imageData' || !ctx.imageDataSrc) return Promise.resolve(false);
    return ctx.enlargeSmartImage(ctx.smart, ctx.imageDataSrc, img);
  }, []);
  const handleSmartImageReady = useCallback((img: HTMLImageElement | null) => {
    smartImagePreviewImgRef.current = img;
  }, []);
  const filesResetKey = useMemo(
    () => (current ? `${current.id}:${current.files.map((f) => `${f.path}:${f.exists ? 1 : 0}:${f.accessDenied ? 1 : 0}:${f.mtimeMs ?? ''}`).join('\0')}` : ''),
    [current?.id, current?.files],
  );
  const isSingleImageFile = Boolean(imageFilePreviewEnabled && current?.kind === 'files' && isSingleImage(current.files) && !localImageFailed);
  const renderFilesCard = () => (
    <ClipboardFilesCard
      entries={displayedFiles}
      totalCount={totalFilesCount}
      loadingMore={loadingMoreFiles}
      loadMoreError={loadMoreFilesError}
      onLoadMore={hasMoreFiles ? handleLoadMoreFiles : undefined}
      canCopy={canCopyDerived}
      onCopy={copyDerivedText}
      onOpenFile={snapshot.capabilities.clipboardOpenTarget ? handleOpenFile : undefined}
      openLabel={t('clipboardOpenFile')}
      resetKey={filesResetKey}
      t={t}
    />
  );
  const renderImagePreviewContent = () => current ? <>
    <ImagePreview
      key={current.id}
      recordId={current.id}
      native={native}
      active={visuallyOpen}
      maxDisplayHeight={isSingleImageFile ? FILE_IMAGE_OVERVIEW_HEIGHT : undefined}
      overviewStage={isSingleImageFile}
      detailScope
      loadDelayMs={detailImageLoadDelayRef.current}
      cacheBust={current.kind === 'files' ? current.files[0]?.mtimeMs : undefined}
      intrinsicWidth={current.width}
      intrinsicHeight={current.height}
      vector={isCurrentLocalSvg}
      t={t}
      enlargeLabel={t('clipboardImageEnlarge')}
      onEnlarge={enlargeInteractive && hasEnlargedPreview(snapshot.capabilities) ? handleImageEnlarge : undefined}
      onImageLoad={handlePreviewImageLoad}
      onImageError={current.kind === 'files' ? handleLocalImageError : undefined}
    />
    {imagePaletteEnabled && <ClipboardImagePalette colors={imagePalette} reserveSlot={isSingleImageFile} canCopy={canCopyDerived} onCopy={copyDerivedText} resetKey={paletteCacheKey ?? current.id} t={t} />}
    {imageQrEnabled && current.kind === 'image' && <ClipboardImageQrBar codes={qrCodes} canCopy={canCopyDerived} canOpen={native && snapshot.capabilities.clipboardOpenTarget} onCopy={copyDerivedText} onOpenUrl={openQrUrl} resetKey={current.id} t={t} />}
    {displayedFiles.length > 0 && renderFilesCard()}
  </> : null;
  const shownBookmarkGroups = shown
    ? resolveRecordBookmarkIds(shown, snapshot.bookmarkGroups)
      .map((bid) => snapshot.bookmarkGroups.find((group) => group.id === bid))
      .filter((group): group is BookmarkGroup => group !== undefined)
    : [];
  const shownBookmarkColors = shownBookmarkGroups.map((group) => group.color);
  const shownBookmarkColor = shownBookmarkColors.length === 1 ? bookmarkColorVar(shownBookmarkColors[0]) : undefined;
  const shownBookmarked = shownBookmarkGroups.length > 0;
  const shownBookmarkDescription = shownBookmarkGroups.length > 0
    ? t('bookmarkAssignedLabel').replace('{names}', shownBookmarkGroups.map((group) => group.name).join(language === 'zh-CN' ? '、' : ', '))
    : undefined;
  const externalInertDimmed = Boolean(snapshot.window.recordsEditorOpen) && editing === null && !confirmDelete && !pickingBookmark && creatingBookmark === null;
  let detailActionRecordId = shown?.id ?? '';
  if (shown && activeDetailView !== 'default') {
    detailActionRecordId = `${shown.id}:${activeDetailView}`;
  }
  const renderTextDetailContent = (record: ClipboardDetailData) => {
    const recordKey = `${record.id}:${record.text.length}:${editRevision}`;
    if (showingImageDataPreview && smart?.kind === 'imageData' && imageDataSrc) {
      return <ClipboardImageDataPreview
        imageData={smart}
        src={imageDataSrc}
        canEnlarge={enlargeInteractive && hasEnlargedPreview(snapshot.capabilities)}
        onEnlarge={handleSmartImageEnlarge}
        onImageReady={handleSmartImageReady}
        onLoadStateChange={setImageDataPreviewState}
        t={t}
      />;
    }
    if (showingMarkdownPreview && markdownPreview) {
      return <Suspense fallback={null}>
        <LazyClipboardMarkdownPreview
          blocks={markdownPreview.blocks}
          onOpenLink={native && snapshot.capabilities.clipboardOpenTarget ? (href) => { void openQrUrl(href); } : undefined}
          t={t}
        />
      </Suspense>;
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
        onError={markLinkPreviewImageFailed}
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
      {smart?.kind === 'number' && <ClipboardNumberCard number={smart} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'id' && <ClipboardIdCard idInfo={smart} locale={language} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
      {smart?.kind === 'ip' && <ClipboardIpCard ipInfo={smart} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
    </>;
  };
  return <section ref={panel} tabIndex={-1} inert={inlineModalOpen} data-external-inert={externalInertDimmed || undefined} className="history-panel clipboard-detail" data-translate-view={renderTranslate || undefined} data-switching={(!renderTranslate && (!current || loading)) || undefined} aria-label={t('clipboardDetailsRegion')} aria-busy={renderTranslate ? translateBusy || busy : loading} onMouseDownCapture={(event) => {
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
    if (event.defaultPrevented) return;
    const target = event.target;
    if (!event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey
      && (event.key === ' ' || event.code === 'Space')
      && target instanceof Element
      && target.closest('.clipboard-image-trigger, .clipboard-smart-image-trigger, [role="tab"]')) {
      event.stopPropagation();
      return;
    }
    const direction = detailPageScrollDirection(event);
    if (!direction) return;
    if (detailActionBlocked || document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR)) return;
    if (!translateActive && (!current || loading)) return;
    if (isDetailPageScrollBound(event.nativeEvent, snapshot)) return;
    if (target instanceof Element && target.closest('input, textarea, select, [contenteditable="true"], [role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"], [role="scrollbar"]')) return;
    event.preventDefault();
    scrollDetail(direction);
  }}>
    {translateMountedRef.current && <Suspense fallback={null}><LazyClipboardDetailTranslate
      t={t}
      snapshot={snapshot}
      command={command}
      native={native}
      active={active}
      translateActive={translateActive}
      renderTranslate={renderTranslate}
      recordId={visualTranslateRecordId}
      busy={busy}
      onExitTranslate={exitDetailMode}
      invalidateIfTextChangedRef={invalidateTranslationRef}
      onTranslateBusyChange={setTranslateBusy}
      onTranslatePainted={handleTranslatePainted}
    /></Suspense>}
    {!renderTranslate && <>
      <ActivityBeam label={t('working')} active={active && (loading || busy || enlarging || linkPreviewLoading || fileTextPreviewLoading || imageOcrLoading)} />
      <header className="clipboard-detail-toolbar" data-tauri-drag-region>
        {toolbarMode}
        {shown && <RecordActions detailMode recordId={detailActionRecordId} allowMarkedDelete t={t} native={native && current !== null && !loading} favorite={shownBookmarked} pinned={shown.isPinned} noted={Boolean(shown.title)} bookmarkColor={shownBookmarkColor} bookmarkColors={shownBookmarkColors} bookmarkDescription={shownBookmarkDescription} bookmarkOpensDialog={snapshot.bookmarkGroups.length !== 1} deleteLabel={t('deleteClipboard')}
          onOpenTarget={openTargetAction}
          onCopy={showToolbarCopy ? handleToolbarCopy : undefined}
          onPaste={showToolbarPaste ? handleToolbarPaste : undefined}
          translateActive={false}
          onTranslate={showToolbarTranslate ? () => action('translate') : undefined}
          onNote={() => { if (current && !snapshot.window.recordsEditorOpen && editing === null) { setConfirmDelete(false); setPickingBookmark(false); setCreatingBookmark(null); setEditing({ id: current.id }); } }} onUpdate={(type) => { if (type === 'delete') { requestDelete(); return false; } if (type === 'favorite') return triggerBookmark(); return action(type); }} busy={busy} retainDelete />}
      </header>
      <HistoryList
        scrollOnly
        shouldIgnorePageKey={(event) => detailActionBlocked || Boolean(document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR)) || isDetailPageScrollBound(event, snapshot)}
        active={visuallyOpen}
        contentKey={`${current?.id ?? ''}:${current?.kind ?? ''}:${current?.text.length ?? 0}:${ocrText.length}:${displayedFiles.length}:${totalFilesCount}:${loading}:${failed ?? ''}:${showingImageDataPreview}:${inImageTextMode}:${activeImageOcr?.status ?? ''}:${showingFileTextPreview}:${activeFileTextPreview?.key ?? ''}:${structuredFormatKind ?? ''}:${activeJsonMode}:${activeMarkdownMode}:${activeTableMode}:${activeCurlMode}:${activeUrlMode}:${linkPreviewEnabled}:${linkPreviewKey ?? ''}:${activeLinkPreviewImage ?? ''}:${activeLinkPreviewTitle ?? ''}:${activeLinkPreviewFinalUrl ?? ''}:${imagePalette.length}:${qrCodes.length}:${localImageFailed}:${singleImage}:${showInvisibleCharacters}`}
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
              ? <div className="history-empty clipboard-ocr-status clipboard-detail-error" role="alert"><span>{t(imageOcrErrorKey)}</span>{imageOcrErrorKind === 'failed' && <button type="button" onClick={() => { requestImageOcr(current.id, current.kind); }}>{t('retry')}</button>}</div>
              : imageOcrEmpty
                ? <div className="history-empty clipboard-ocr-status" role="status">{t('clipboardImageOcrEmpty')}</div>
                : null
        ) : current ? <div className="clipboard-detail-content" key={current.id}>
          {current.kind === 'text'
            ? renderTextDetailContent(current)
            : showingImageText
              ? <div className="clipboard-detail-text" data-tauri-drag-region="false">
                {ocrPreview?.chunks
                  ? ocrPreview.chunks.map((chunk, index) => (
                    <div
                      key={index}
                      className="clipboard-detail-chunk"
                      style={{ '--chunk-lines': chunk.lines } as CSSProperties}
                    >
                      {chunk.text}
                    </div>
                  ))
                  : (ocrPreview?.text ?? ocrText)}
              </div>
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
        </div> : failed ? <div className="history-empty clipboard-detail-error" role="alert">{t(failed === 'unavailable' ? 'clipboardDetailUnavailable' : 'clipboardDetailLoadError')}{failed === 'retry' && <button type="button" onClick={() => { if (subFailed.current) setSubAttempt((value) => value + 1); setAttempt((value) => value + 1); }}>{t('retry')}</button>}</div> : null}
      </HistoryList>
      {current ? <footer className="clipboard-detail-metadata">
        <div><span>{t('clipboardDetailApplication')}</span><RecordHeading date={current.date} label={current.sourceApp?.name ?? t('clipboardUnknownApp')} sourceApp={current.sourceApp} decorativeIcon /></div>
        {detailTypeLabel !== null && <div data-meta="type"><span>{t('clipboardDetailType')}</span><span>{detailTypeLabel}</span></div>}
        {current.kind === 'text' || showingImageText
          ? <div data-meta="characters"><span>{t('clipboardDetailCharacters')}</span><span>{(current.kind === 'text' ? (derivedTextCharacterCount ?? current.characterCount ?? countUnicodeScalars(current.text)) : ocrCharacterCount)?.toLocaleString('en')}</span></div>
          : isMultiFile || (current.kind === 'files' && detailSizeLabel === null)
            ? <div data-meta="count"><span>{t('clipboardDetailCount')}</span><span>{totalFilesCount.toLocaleString('en')}</span></div>
            : <div data-meta="size"><span>{t('clipboardDetailSize')}</span><span>{detailSizeLabel ?? '—'}</span></div>}
        {copiedTimeLabel !== null && <div data-meta="copied"><span>{t('clipboardDetailCopied')}</span><time dateTime={current.date}>{copiedTimeLabel}</time></div>}
      </footer> : loading && shown ? <footer className="clipboard-detail-metadata" aria-hidden="true" style={{ visibility: 'hidden' }}><div /><div /><div /><div /></footer> : null}
    </>}
    {editing && (() => {
      const editingBookmarkMarked = Boolean(
        current?.id === editing.id
        && resolveRecordBookmarkIds(current, snapshot.bookmarkGroups).length > 0,
      );
      const editingConfirmDelete = current?.id === editing.id
        ? shouldConfirmRecordDelete(current.isPinned)
        : false;
      const editingDeleteDescription = current?.id === editing.id
        ? markedDeleteDescription(t, {
          isPinned: current.isPinned,
          isFavorite: editingBookmarkMarked,
        })
        : undefined;
      return <Suspense fallback={null}><LazyClipboardEditor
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
          if (saved.kind === 'text') {
            invalidateTranslationRef.current?.(editing.id, saved.text);
            deleteSmartTabCacheForRecord(editing.id);
            setEditRevision((rev) => rev + 1);
            if (detailRef.current?.id === editing.id && saved.text !== detailRef.current.text) {
              setOpenTargetKind(null);
            }
          }
          setDetail((value) => {
            if (!value || value.id !== editing.id) return value;
            const textChanged = saved.kind === 'text' && saved.text !== value.text;
            const next = {
              ...value,
              title: saved.title,
              ...(saved.kind === 'text'
                ? {
                  text: saved.text,
                  characterCount: countUnicodeScalars(saved.text),
                  textSubtype: classifyRecordTextSubtype(saved.text),
                  ...(textChanged ? { openTargetKind: undefined, linkPreview: undefined } : {}),
                }
                : {}),
            };
            cachePut(next);
            return next;
          });
        }}
        onReturnFocus={(deleted) => { if (!deleted) returnFocusAction.current = 'note'; }}
      /></Suspense>;
    })()}
    {confirmDelete && current && <ClipboardDeleteConfirm t={t} native={native} portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined} description={markedDeleteDescription(t, { isPinned: current.isPinned, isFavorite: resolveRecordBookmarkIds(current, snapshot.bookmarkGroups).length > 0 })} onCancel={() => { returnFocusAction.current = 'delete'; setConfirmDelete(false); }} onConfirm={() => { setConfirmDelete(false); void action('delete'); }} />}
    {creatingBookmark && current && <BookmarkGroupDialog
      mode="create"
      groups={snapshot.bookmarkGroups}
      native={native}
      portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined}
      t={t}
      onCancel={() => { returnFocusAction.current = 'favorite'; setCreatingBookmark(null); }}
      onSaved={(saved) => {
        const baseIds = creatingBookmark.draftBookmarkIds;
        const nextIds = baseIds.length < MAX_RECORD_BOOKMARKS && !baseIds.includes(saved.id)
          ? [...baseIds, saved.id]
          : baseIds;
        returnFocusAction.current = 'favorite';
        setCreatingBookmark(null);
        void setRecordBookmarks(nextIds, true);
      }}
    />}
    {pickingBookmark && current && <BookmarkPickerDialog
      groups={snapshot.bookmarkGroups}
      currentBookmarkIds={resolveRecordBookmarkIds(current, snapshot.bookmarkGroups)}
      native={native}
      portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined}
      t={t}
      onCancel={() => { returnFocusAction.current = 'favorite'; setPickingBookmark(false); }}
      onConfirm={(nextBookmarkIds) => {
        returnFocusAction.current = 'favorite';
        setPickingBookmark(false);
        void setRecordBookmarks(nextBookmarkIds);
      }}
      onCreateGroup={(draftBookmarkIds) => {
        setPickingBookmark(false);
        setCreatingBookmark({ draftBookmarkIds });
      }}
    />}
  </section>;
});
