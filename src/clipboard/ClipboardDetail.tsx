import { clipboardOpenTarget } from './openTarget';
import { useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { ViewProps } from '../App';
import { RecordActions } from '../shared/RecordActions';
import { RecordHeading } from '../shared/RecordHeading';
import { ActivityBeam } from '../shared/ActivityBeam';
import { ActionTooltipHost } from '../shared/ActionTooltip';
import { HistoryList } from '../shared/HistoryList';
import { CLIPBOARD_DETAIL_ACTION_EVENT } from '../shared/clipboardRightKeys';
import { useClipboardEscape } from '../shared/clipboardEscape';
import { ClipboardDeleteConfirm, markedDeleteDescription } from './ClipboardDeleteConfirm';
import { ClipboardEditor } from './ClipboardEditor';
import { ImagePreview, isSingleImage, type FileEntry } from './ClipboardMedia';
import { ClipboardRichText } from './ClipboardRichText';
import { ClipboardDetailTranslate } from './ClipboardTranslatePane';
import { useClipboardTranslationSession } from './translationSession';
import {
  ClipboardColorCard,
  ClipboardCronCard,
  ClipboardDateTimeCard,
  ClipboardDecodedCard,
  ClipboardFilesCard,
  ClipboardImageDataBar,
  ClipboardImageDataPreview,
  ClipboardImagePalette,
  ClipboardImageQrBar,
  ClipboardJsonBar,
  ClipboardJwtCard,
  ClipboardMathCard,
  ClipboardNumberCard,
  ClipboardQrPreview,
  ClipboardTimestampCard,
  ClipboardUrlCard,
  type ImageDataViewMode,
  type JsonViewMode,
} from './ClipboardSmartDetail';
import { ClipboardTextPreview } from './ClipboardTextPreview';
import { extractImagePalette } from './imagePalette';
import { prepareSmartImageForEnlarge } from './imageDataExport';
import { packQrModules, type QrMatrix } from './qrEncoder';
import { analyzeSmartDetail, canEncodeQr, normalizeQrPayload, type SmartImageData } from './smartDetail';
import { resolveLanguage } from '../shared/i18n';
import type { ClipboardResult } from '../shared/contracts';
import type { ClipboardRecord } from './useClipboard';
import './clipboard.css';

export interface ClipboardDetailData extends ClipboardRecord {
  width: number | null;
  height: number | null;
  size: number | null;
  characterCount: number | null;
  richTextFormat?: 'html' | 'rtf' | 'html+rtf';
  richTextHtml?: string;
  files: FileEntry[];
  imageIndexStatus?: 'unindexed' | 'pending' | 'failed' | 'empty' | 'indexed';
  ocrText?: string;
  openTargetKind?: 'file' | 'link' | 'email' | null;
}

const QR_PREVIEW_DWELL_MS = 150;

function richFormatLabel(format: NonNullable<ClipboardDetailData['richTextFormat']>, t: ViewProps['t']) {
  return format === 'html+rtf'
    ? t('clipboardDetailRichFormatBoth')
    : format === 'html'
      ? t('clipboardDetailRichFormatHtml')
      : t('clipboardDetailRichFormatRtf');
}

function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes.toLocaleString('en')} B`;
  return bytes < 1024 * 1024 ? `${(bytes / 1024).toLocaleString('en', { maximumFractionDigits: 1 })} KB` : `${(bytes / (1024 * 1024)).toLocaleString('en', { maximumFractionDigits: 1 })} MB`;
}

function sameFileEntries(a: FileEntry[], b: FileEntry[]) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    const x = a[i];
    const y = b[i];
    if (x.path !== y.path || x.name !== y.name || x.exists !== y.exists || x.isDir !== y.isDir || x.isImage !== y.isImage || x.iconDataUrl !== y.iconDataUrl) return false;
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
    && a.isPinned === b.isPinned
    && a.ocrText === b.ocrText
    && a.imageIndexStatus === b.imageIndexStatus
    && a.richTextFormat === b.richTextFormat
    && a.richTextHtml === b.richTextHtml
    && a.openTargetKind === b.openTargetKind
    && a.characterCount === b.characterCount
    && a.size === b.size
    && a.width === b.width
    && a.height === b.height
    && a.sourceApp?.name === b.sourceApp?.name
    && a.sourceApp?.iconDataUrl === b.sourceApp?.iconDataUrl
    && sameFileEntries(a.files, b.files);
}

export function ClipboardDetail({ snapshot, native, t, command }: ViewProps) {
  const id = snapshot.window.clipboardDetailId;
  const active = snapshot.window.clipboardVisible && snapshot.window.clipboardDetailVisible;
  const [detail, setDetail] = useState<ClipboardDetailData | null>(null);
  const [failed, setFailed] = useState<'unavailable' | 'retry' | null>(null);
  const [loading, setLoading] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [busy, setBusy] = useState(false);
  const [enlarging, setEnlarging] = useState(false);
  const [textViewMode, setTextViewMode] = useState<'rich' | 'plain'>('rich');
  const [jsonMode, setJsonMode] = useState<JsonViewMode>('original');
  const [imageDataMode, setImageDataMode] = useState<ImageDataViewMode>('preview');
  const [imageDataDims, setImageDataDims] = useState<{ width: number; height: number } | null>(null);
  const [showQr, setShowQr] = useState(() => Boolean(snapshot.window.clipboardDetailQr));
  const [qrCodes, setQrCodes] = useState<string[]>([]);
  const [imagePalette, setImagePalette] = useState<string[]>([]);
  const [openTargetKind, setOpenTargetKind] = useState<'file' | 'link' | 'email' | null>(null);
  const [recognizedEmpty, setRecognizedEmpty] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [editing, setEditing] = useState<{ id: string } | null>(null);
  const operation = useRef(0);
  const processing = useRef(false);
  const enlargingRef = useRef(false);
  const paletteRecord = useRef<string | null>(null);
  const panel = useRef<HTMLElement>(null);
  const returnFocusAction = useRef<'note' | 'delete' | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const pinned = useRef<HTMLDivElement>(null);
  const detailCacheRef = useRef(new Map<string, ClipboardDetailData>());
  const paletteCacheRef = useRef(new Map<string, string[]>());
  const paletteTimerRef = useRef<number | null>(null);
  const cachePut = (record: ClipboardDetailData) => {
    const cache = detailCacheRef.current;
    cache.delete(record.id);
    cache.set(record.id, record);
    if (cache.size > 32) {
      const oldest = cache.keys().next().value;
      if (oldest !== undefined) cache.delete(oldest);
    }
  };
  useEffect(() => {
    setEditing(null);
    if (!active) {
      returnFocusAction.current = null;
      detailCacheRef.current.clear();
      paletteCacheRef.current.clear();
    }
  }, [active, snapshot.window.recordsSession]);
  useEffect(() => {
    detailCacheRef.current.clear();
    paletteCacheRef.current.clear();
  }, [snapshot.window.recordsSession]);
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
  useEffect(() => {
    setShowQr(Boolean(snapshot.window.clipboardDetailQr));
  }, [snapshot.window.clipboardDetailQr]);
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
        detailCacheRef.current.clear();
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
    ++operation.current; processing.current = false; enlargingRef.current = false; paletteRecord.current = null;
    if (paletteTimerRef.current !== null) { window.clearTimeout(paletteTimerRef.current); paletteTimerRef.current = null; }
    setBusy(false); setEnlarging(false); setFailed(null); setRecognizedEmpty(false); setConfirmDelete(false); setTextViewMode('rich'); setJsonMode('original'); setImageDataMode('preview'); setImageDataDims(null); setShowQr(Boolean(snapshot.window.clipboardDetailQr)); setQrCodes([]); setOpenTargetKind(null);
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
          detailCacheRef.current.delete(id);
          setDetail(null);
          setFailed((error instanceof Error ? error.message : error) === 'not_found' ? 'unavailable' : 'retry');
        }
      } finally { if (!disposed && current === request) setLoading(false); }
    };
    loadDetailRef.current = load;
    const cached = attempt === 0 && !subFailed.current ? detailCacheRef.current.get(id) : undefined;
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
  const cachedForId = active && native && id && attempt === 0 && !subFailed.current ? detailCacheRef.current.get(id) ?? null : null;
  const shown = active && !failed ? (detail?.id === id ? detail : cachedForId ?? detail) : null;
  const current = shown?.id === id ? shown : null;
  const singleImage = shown?.kind === 'image' || shown?.kind === 'files' && isSingleImage(shown.files);
  const canTranslate = shown?.kind === 'text' ? !!shown.text.trim() : shown?.kind === 'image' && snapshot.capabilities.imageOcr && shown.imageIndexStatus !== 'empty' && !recognizedEmpty;
  const canOcr = canTranslate && shown?.kind === 'image';
  const smart = useMemo(() => (current?.kind === 'text' ? analyzeSmartDetail(current.text) : null), [current?.kind, current?.text]);
  const hasRichPreview = Boolean(current?.kind === 'text' && current.richTextHtml);
  const showingRich = hasRichPreview && textViewMode === 'rich';
  const displayedText = current?.kind === 'text' && smart?.kind === 'json'
    ? (jsonMode === 'pretty' ? smart.pretty : jsonMode === 'minified' ? smart.minified : current.text)
    : current?.text ?? '';
  const imageDataSrc = smart?.kind === 'imageData' ? smart.src : null;
  useEffect(() => { setImageDataDims(null); }, [imageDataSrc]);
  const qrPayload = useMemo(() => (current?.kind === 'text' ? normalizeQrPayload(displayedText) : ''), [current?.kind, displayedText]);
  const canShowQr = Boolean(current?.kind === 'text' && canEncodeQr(displayedText));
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
    if (!singleImage) { paletteRecord.current = null; setImagePalette([]); }
  }, [singleImage]);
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
  async function runQrCommand<T>(name: string, matrix: QrMatrix): Promise<{ ok: boolean; value?: T }> {
    if (!native || !current || loading) return { ok: false };
    const revision = operation.current;
    try {
      const value = await invoke<T>(name, { size: matrix.size, modules: packQrModules(matrix) });
      return { ok: operation.current === revision, value };
    } catch {
      return { ok: false };
    }
  }
  async function copyQrImage(matrix: QrMatrix): Promise<boolean> {
    if (!snapshot.capabilities.clipboardWrite) return false;
    return (await runQrCommand('clipboard_qr_image_copy', matrix)).ok;
  }
  async function saveQrImage(matrix: QrMatrix): Promise<boolean> {
    if (!snapshot.capabilities.localBackup) return false;
    const result = await runQrCommand<boolean>('clipboard_qr_image_save', matrix);
    return result.ok && result.value !== false;
  }
  async function enlargeQrImage(matrix: QrMatrix): Promise<boolean> {
    if (!native || !current || loading || enlargingRef.current || !snapshot.capabilities.nativeChrome) return false;
    const revision = operation.current;
    enlargingRef.current = true;
    setEnlarging(true);
    try {
      return (await runQrCommand('clipboard_qr_enlarge', matrix)).ok;
    } finally {
      if (operation.current === revision) {
        enlargingRef.current = false;
        setEnlarging(false);
      }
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
  async function action(type: 'translate' | 'ocr' | 'favorite' | 'pin' | 'delete'): Promise<boolean> {
    const process = type === 'translate' || type === 'ocr';
    if (!current || loading || processing.current && (process || type === 'delete')) return false;
    const revision = operation.current;
    if (process) { processing.current = true; setBusy(true); }
    try {
      if (process) await invoke('clipboard_record_process', { recordId: current.id, action: type });
      else await invoke('clipboard_record_update', { recordId: current.id, action: type });
      return operation.current === revision;
    } catch (error) {
      const code = error instanceof Error ? error.message : String(error);
      if (operation.current === revision && process && code === 'ocr_no_text' && current.kind === 'image') {
        setRecognizedEmpty(true);
      }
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
  function setQrActive(next: boolean) {
    setShowQr(next);
    void command('clipboard_detail_qr_set', { active: next });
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
    localQr: showQr,
    onLocalDetailModeExit: () => { setShowQr(false); },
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
  const ocrActive = Boolean(
    active
    && snapshot.window.clipboardDetailVisible
    && snapshot.window.clipboardDetailOcr
    && !translateActive
    && current?.kind === 'image'
    && snapshot.window.clipboardDetailId === current.id,
  );
  const ocrText = current?.kind === 'image' ? (current.ocrText ?? '') : '';
  useEffect(() => {
    if (translateActive) setShowQr(false);
  }, [translateActive]);
  useEffect(() => {
    if (current?.kind === 'text') translationSession.invalidateIfTextChanged(current.id, current.text);
  }, [current?.id, current?.kind, current?.text, translationSession.invalidateIfTextChanged]);
  useEffect(() => {
    if (showQr && current && !canShowQr) setQrActive(false);
  }, [showQr, current, canShowQr]);
  useEffect(() => { list.current?.scrollTo(0, 0); }, [ocrActive]);
  const qrInteractive = native && current !== null && !loading;
  const language = resolveLanguage(snapshot.locale);
  const mac = snapshot.capabilities.platform === 'macos';
  const effectiveOpenTarget = current?.kind === 'text' && snapshot.capabilities.clipboardOpenTarget && current.openTargetKind !== undefined
    ? (current.openTargetKind === 'file' || current.openTargetKind === 'link' || current.openTargetKind === 'email' ? current.openTargetKind : null)
    : openTargetKind;
  const openTargetAction = current && effectiveOpenTarget ? {
    kind: effectiveOpenTarget,
    label: effectiveOpenTarget === 'file' ? t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager')
      : effectiveOpenTarget === 'link' ? t('clipboardQrOpenLink') : t('clipboardShortcutOpenTarget'),
    tooltip: effectiveOpenTarget === 'email' ? t('clipboardOpenEmail') : undefined,
    onClick: () => openCurrentTarget(),
  } : undefined;
  const qrAction = canShowQr ? {
    active: showQr,
    label: t('clipboardQrGenerate'),
    onClick: () => { setQrActive(!showQr); return true; },
  } : undefined;
  return <section ref={panel} tabIndex={-1} inert={Boolean(snapshot.window.recordsEditorOpen) || editing !== null || confirmDelete} className="history-panel clipboard-detail" data-qr-view={(!translateActive && showQr && canShowQr) || undefined} data-translate-view={translateActive || undefined} data-switching={(!translateActive && (!current || loading)) || undefined} aria-label={t('clipboardDetailsRegion')} aria-busy={translateActive ? translateBusy || busy : loading} onMouseDownCapture={(event) => {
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
      <ActivityBeam label={t('working')} active={active && (loading || busy || enlarging || (ocrActive && !ocrText))} />
      <header className="clipboard-detail-toolbar" data-tauri-drag-region>
        {hasRichPreview && <div className="clipboard-detail-mode" role="group" aria-label={t('clipboardRichPreviewMode')} data-tauri-drag-region="false">
          <button type="button" aria-pressed={!showQr && showingRich} data-tooltip={t('clipboardRichView')} data-tooltip-side="bottom" onClick={() => { setTextViewMode('rich'); setQrActive(false); }}>{t('clipboardRichView')}</button>
          <button type="button" aria-pressed={!showQr && !showingRich} data-tooltip={t('clipboardPlainView')} data-tooltip-side="bottom" onClick={() => { setTextViewMode('plain'); setQrActive(false); }}>{t('clipboardPlainView')}</button>
        </div>}
        {shown && <RecordActions detailMode recordId={shown.id} allowMarkedDelete t={t} native={native && current !== null && !loading} favorite={shown.isFavorite} pinned={shown.isPinned} deleteLabel={t('deleteClipboard')}
          tooltipSide="bottom" onOpenTarget={openTargetAction}
          onCopy={ocrActive && ocrText && canCopyDerived ? () => copyDerivedText(ocrText, current.id) : undefined}
          onPaste={ocrActive && ocrText && canPasteDerived ? () => pasteDerivedText(ocrText, current.id) : undefined}
          onQrCode={qrAction}
          translateActive={false}
          ocrActive={ocrActive}
          onTranslate={canTranslate ? () => action('translate') : undefined} onOcr={canOcr ? () => (ocrActive ? exitDetailMode() : action('ocr')) : undefined}
          onNote={() => { if (current && !snapshot.window.recordsEditorOpen && editing === null) { setConfirmDelete(false); setEditing({ id: current.id }); } }} onUpdate={(type) => { if (type === 'delete') { requestDelete(); return false; } return action(type); }} busy={busy} retainDelete />}
      </header>
      <HistoryList scrollOnly active={active} scrollLabel={t('scrollRecordsAria')} list={list} pinnedList={pinned} pinned={[]} onNearEnd={() => {}}>
        {current ? <div className="clipboard-detail-content" key={current.id}>
          {current.kind === 'text'
            ? (showQr && canShowQr
              ? <ClipboardQrPreview
                text={qrPayload}
                recordId={current.id}
                canCopy={qrInteractive && snapshot.capabilities.clipboardWrite}
                canSave={qrInteractive && snapshot.capabilities.localBackup}
                canEnlarge={qrInteractive && snapshot.capabilities.nativeChrome}
                onCopyImage={copyQrImage}
                onSaveImage={saveQrImage}
                onEnlarge={enlargeQrImage}
                t={t}
              />
              : showingRich && current.richTextHtml
                ? <ClipboardRichText html={current.richTextHtml} />
                : <>
                  {smart?.kind === 'json' && <ClipboardJsonBar mode={jsonMode} onModeChange={setJsonMode} t={t} />}
                  {smart?.kind === 'imageData' && <ClipboardImageDataBar imageData={smart} mode={imageDataMode} onModeChange={setImageDataMode} dimensions={imageDataDims} t={t} />}
                  {smart?.kind === 'imageData' && imageDataMode === 'preview'
                    ? <ClipboardImageDataPreview
                      imageData={smart}
                      canEnlarge={qrInteractive && snapshot.capabilities.nativeChrome}
                      onEnlarge={(img) => enlargeSmartImage(smart, img)}
                      onDimensions={setImageDataDims}
                      t={t}
                    />
                    : <ClipboardTextPreview as="div" text={displayedText} className="clipboard-detail-text" data-tauri-drag-region="false" />}
                  {smart?.kind === 'color' && <ClipboardColorCard color={smart} />}
                  {smart?.kind === 'timestamp' && <ClipboardTimestampCard timestamp={smart} locale={language} t={t} />}
                  {smart?.kind === 'datetime' && <ClipboardDateTimeCard dateTime={smart} locale={language} t={t} />}
                  {smart?.kind === 'url' && <ClipboardUrlCard url={smart} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />}
                  {smart?.kind === 'jwt' && <ClipboardJwtCard jwt={smart} locale={language} t={t} />}
                  {smart?.kind === 'cron' && <ClipboardCronCard cron={smart} locale={language} t={t} />}
                  {smart?.kind === 'math' && <ClipboardMathCard math={smart} t={t} />}
                  {smart?.kind === 'number' && <ClipboardNumberCard number={smart} t={t} />}
                  {smart?.kind === 'decoded' && <ClipboardDecodedCard decoded={smart} t={t} />}
                </>)
            : current.kind === 'image' && ocrActive
              ? (ocrText ? <div className="clipboard-detail-text" data-tauri-drag-region="false">{ocrText}</div> : null)
              : singleImage
              ? <>
                <ImagePreview
                  key={current.id}
                  recordId={current.id}
                  native={native}
                  active={active}
                  t={t}
                  enlargeLabel={t('clipboardImageEnlarge')}
                  onEnlarge={qrInteractive && snapshot.capabilities.nativeChrome ? () => enlargeRecordImage(current.id) : undefined}
                  onImageLoad={(img) => {
                    if (paletteRecord.current === current.id) return;
                    paletteRecord.current = current.id;
                    const cached = paletteCacheRef.current.get(current.id);
                    if (cached) {
                      setImagePalette(cached);
                      return;
                    }
                    const targetRecordId = current.id;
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
                  }}
                />
                <ClipboardImagePalette colors={imagePalette} canCopy={canCopyDerived} onCopy={copyDerivedText} t={t} />
                {current.kind === 'image' && <ClipboardImageQrBar codes={qrCodes} canCopy={canCopyDerived} canOpen={native && snapshot.capabilities.clipboardOpenTarget} onCopy={copyDerivedText} onOpenUrl={openQrUrl} t={t} />}
                {current.files.length > 0 && <ClipboardFilesCard entries={current.files} compact canCopy={canCopyDerived} onCopy={copyDerivedText}
                  onReveal={snapshot.capabilities.clipboardOpenTarget ? (index) => revealFile(index) : undefined}
                  revealLabel={t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager')} t={t} />}
              </>
              : <ClipboardFilesCard entries={current.files} canCopy={canCopyDerived} onCopy={copyDerivedText}
                onReveal={snapshot.capabilities.clipboardOpenTarget ? (index) => revealFile(index) : undefined}
                revealLabel={t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager')} t={t} />}
        </div> : failed ? <div className="history-empty" role="alert">{t(failed === 'unavailable' ? 'clipboardDetailUnavailable' : 'clipboardDetailLoadError')}{failed === 'retry' && <button type="button" data-tooltip={t('retry')} onClick={() => { if (subFailed.current) setSubAttempt((value) => value + 1); setAttempt((value) => value + 1); }}>{t('retry')}</button>}</div> : null}
      </HistoryList>
      {current ? <footer className="clipboard-detail-metadata">
        <div><span>{t('clipboardDetailApplication')}</span><RecordHeading date={current.date} label={current.sourceApp?.name ?? 'Nami'} sourceApp={current.sourceApp} /></div>
        {!ocrActive && current.width != null && current.height != null && <div><span>{t('clipboardDetailDimensions')}</span><span>{current.width} × {current.height}</span></div>}
        {!ocrActive && current.size != null && <div><span>{t('clipboardDetailSize')}</span><span>{formatSize(current.size)}</span></div>}
        {(current.kind === 'text' || ocrActive) && <div><span>{t('clipboardDetailCharacters')}</span><span>{(current.kind === 'text' ? current.characterCount : ocrText ? Array.from(ocrText).length : null)?.toLocaleString('en')}</span></div>}
        {current.kind === 'text' && current.richTextFormat && <div><span>{t('clipboardDetailFormat')}</span><span>{richFormatLabel(current.richTextFormat, t)}</span></div>}
      </footer> : loading && shown ? <footer className="clipboard-detail-metadata" aria-hidden="true" style={{ visibility: 'hidden' }}><div /><div /><div /></footer> : null}
    </>}
    {editing && <ClipboardEditor recordId={editing.id} t={t} portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined} onClose={() => setEditing(null)} onSaved={(saved) => {
      if (saved.kind === 'text') translationSession.invalidateIfTextChanged(editing.id, saved.text);
      setDetail((value) => {
        if (!value || value.id !== editing.id) return value;
        const next = { ...value, title: saved.title, ...(saved.kind === 'text' ? { text: saved.text, characterCount: Array.from(saved.text).length } : {}) };
        cachePut(next);
        return next;
      });
    }} onReturnFocus={() => { returnFocusAction.current = 'note'; }} />}
    {confirmDelete && current && <ClipboardDeleteConfirm t={t} native={native} portalTarget={panel.current?.closest('.clipboard-detail-slot') ?? undefined} description={markedDeleteDescription(t, current)} onCancel={() => { returnFocusAction.current = 'delete'; setConfirmDelete(false); }} onConfirm={() => { setConfirmDelete(false); void action('delete'); }} />}
    <ActionTooltipHost />
  </section>;
}
