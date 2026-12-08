import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { flushSync } from 'react-dom';
import { listen } from '@tauri-apps/api/event';
import { ArrowLeftRight, ChevronsUpDown, ClipboardPaste, Globe, Maximize2, X } from 'lucide-react';
import type { MessageKey } from '../shared/i18n';
import type { ViewProps } from '../App';
import { ClipboardFeedbackToast, type ClipboardFeedbackNotice } from '../clipboard/ClipboardFeedbackToast';
import type { ClipboardFeedbackKind } from '../clipboard/clipboardFeedback';
import { ActionTooltipHost } from '../shared/ActionTooltip';
import { ActivityBeam } from '../shared/ActivityBeam';
import { createOutsideInteractionSwallower, ShortcutsPopover, type ShortcutEntry, type ShortcutGroup } from '../shared/HistoryFooter';
import { HistoryList } from '../shared/HistoryList';
import { RecordMenu, recordMenuItems, type RecordMenuItem } from '../shared/RecordMenu';
import { SearchableDropdown, ServiceMark } from '../shared/SearchableDropdown';
import { useReducedMotion } from '../shared/useReducedMotion';
import { autoDetectOption, languageName, providerLanguages, supportsLanguage, type TranslationEngine as Engine } from '../shared/languages';
import { appleLanguagePackMissing, availableTranslationServices, localizeTranslationError, supportsLanguageWithFallback, translationRecoveryServices, translationServices } from '../shared/translationServices';
import { clipboardCopyBinding, eventTargetElement, hasActiveTextSelection, isClipboardCopyKey } from '../shared/clipboardShortcuts';
import { inputWithinLimits } from '../shared/input';
import { displaySource, dragSourceSelection, editSource, sourceDragDelta } from '../shared/source';
import { editsText, globalTranslationActions, keycapLabels, matchesBinding, modifierKey, shortcutTitles, type KeyBinding, type ShortcutAction } from '../shared/shortcuts';
import { translationShortcutEnabled, type ClipboardResult, type TranslationOutput, type TranslationPreferences } from '../shared/contracts';
import { HistoryIcon } from './HistoryIcon';

type Popup = 'source' | 'detailLanguage' | 'engine';
type TextResultItem = 'primary' | 'secondary' | 'source';
type ResultItem = TextResultItem | 'image';
type ScreenshotOcrStatus = 'pending' | 'ready' | 'empty' | 'failed';
type ScreenshotSession = {
  id: string;
  width: number;
  height: number;
  sizeBytes?: number;
  capturedAtMs: number;
  ocrStatus: ScreenshotOcrStatus;
  ocrError?: string | null;
};
type SelectionTakeContext = {
  text: string;
  error: string | null;
  presentationId?: number;
  screenshot?: {
    id: string;
    width: number;
    height: number;
    sizeBytes?: number;
    capturedAtMs?: number;
    ocrStatus: ScreenshotOcrStatus;
  } | null;
};
type ScreenshotOcrReadyPayload = {
  id: string;
  status: 'ready' | 'empty' | 'failed';
  text?: string | null;
  error?: string | null;
};
type TranslationRequest = { text: string; source: string; targets: string[] };
type TargetMapping = { totalTargets: number; targetLanguages: string[]; slotIndices: number[] };
type PartialTranslation = { id: string; translations: string[]; sourceLanguage: string; errors: (string | null)[] };
type CachedTargetEntry = {
  translatedText: string;
  actualEngine: Engine;
  resolvedSource: string;
  detections: TranslationOutput['translation']['detections'];
};

const MAX_SESSION_CACHE_ENTRIES = 64;

const TEXT_RESULT_ITEMS: readonly ResultItem[] = ['primary', 'secondary', 'source'];
const SCREENSHOT_RESULT_ITEMS: readonly ResultItem[] = ['primary', 'secondary', 'source', 'image'];
const CONTEXT_MENU_LABEL_KEYS: Record<TextResultItem, { paste: MessageKey; copy: MessageKey; switchLanguage: MessageKey }> = {
  primary: {
    paste: 'translationMenuPastePrimary',
    copy: 'translationMenuCopyPrimary',
    switchLanguage: 'translationMenuSwitchPrimaryLanguage',
  },
  secondary: {
    paste: 'translationMenuPasteSecondary',
    copy: 'translationMenuCopySecondary',
    switchLanguage: 'translationMenuSwitchSecondaryLanguage',
  },
  source: {
    paste: 'translationMenuPasteSource',
    copy: 'translationMenuCopySource',
    switchLanguage: 'translationMenuSwitchSourceLanguage',
  },
};
const ROW_DBLCLICK_SUPPRESS_MS = 600;
const SHORTCUTS_CLOSE_MS = 120;
const TRANSLATION_STRATEGY_VERSION = 1;
const SOURCE_DRAG_MOVE_THRESHOLD = 3;
const AUTO_TRANSLATE_DELAY_MS = 450;
let sourceMeasure: CanvasRenderingContext2D | null | undefined;

function sourcePrefixWidth(font: string, prefix: string) {
  sourceMeasure ??= document.createElement('canvas').getContext('2d');
  if (!sourceMeasure) return prefix.length;
  sourceMeasure.font = font;
  return sourceMeasure.measureText(prefix).width;
}

const PREVIEW_SINGLE_LINE_MAX_CHARS = 256;

function previewSingleLine(text: string): string {
  const sample = text.length > PREVIEW_SINGLE_LINE_MAX_CHARS
    ? text.slice(0, PREVIEW_SINGLE_LINE_MAX_CHARS)
    : text;
  return sample.replace(/[\r\n\t]+/g, ' ').replace(/\s{2,}/g, ' ').trim();
}

function resolveTargetRowPreview(
  showOcrEmpty: boolean,
  errored: boolean,
  pending: boolean,
  visible: boolean,
  text: string,
  failedLabel: string,
  loadingLabel: string,
): string {
  if (showOcrEmpty) return '-';
  if (errored) return failedLabel;
  if (pending) return loadingLabel;
  return visible ? previewSingleLine(text) : '';
}

function formatScreenshotTime(epochMs: number): string {
  const date = new Date(epochMs);
  if (Number.isNaN(date.getTime())) return '';
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

function formatScreenshotSize(bytes?: number): string {
  if (!bytes || !Number.isFinite(bytes) || bytes <= 0) return '';
  if (bytes < 1024) return `${Math.round(bytes).toLocaleString('en')} B`;
  return bytes < 1024 * 1024
    ? `${(bytes / 1024).toLocaleString('en', { maximumFractionDigits: 1 })} KB`
    : `${(bytes / (1024 * 1024)).toLocaleString('en', { maximumFractionDigits: 1 })} MB`;
}

function formatScreenshotSummary(shot: ScreenshotSession): string {
  const parts: string[] = [];
  const time = formatScreenshotTime(shot.capturedAtMs);
  if (time) parts.push(time);
  if (shot.width > 0 && shot.height > 0) parts.push(`${shot.width}×${shot.height}`);
  const size = formatScreenshotSize(shot.sizeBytes);
  if (size) parts.push(size);
  return parts.join(' · ');
}

function translationCacheKey(
  engine: Engine,
  autoFallback: boolean,
  requestedSource: string,
  target: string,
  text: string,
): string {
  return JSON.stringify([engine, autoFallback ? 1 : 0, requestedSource, target, TRANSLATION_STRATEGY_VERSION, text]);
}

function readSessionCache(
  cache: Map<string, CachedTargetEntry>,
  engine: Engine,
  autoFallback: boolean,
  requestedSource: string,
  target: string,
  text: string,
): CachedTargetEntry | undefined {
  const key = translationCacheKey(engine, autoFallback, requestedSource, target, text);
  const hit = cache.get(key);
  if (!hit) return undefined;
  cache.delete(key);
  cache.set(key, hit);
  return hit;
}

function writeSessionCacheKey(
  cache: Map<string, CachedTargetEntry>,
  key: string,
  entry: CachedTargetEntry,
) {
  if (cache.has(key)) {
    cache.delete(key);
  } else if (cache.size >= MAX_SESSION_CACHE_ENTRIES) {
    const oldest = cache.keys().next().value;
    if (oldest !== undefined) cache.delete(oldest);
  }
  cache.set(key, entry);
}

function cacheTargetEntry(
  cache: Map<string, CachedTargetEntry>,
  requestedEngine: Engine,
  autoFallback: boolean,
  requestedSource: string,
  target: string,
  text: string,
  entry: CachedTargetEntry,
) {
  writeSessionCacheKey(cache, translationCacheKey(requestedEngine, autoFallback, requestedSource, target, text), entry);
  const concreteSource = requestedSource === 'auto'
    && entry.resolvedSource
    && entry.resolvedSource !== 'auto'
    && entry.resolvedSource !== 'und'
    && entry.resolvedSource !== 'mul'
    ? entry.resolvedSource
    : null;
  if (concreteSource) {
    writeSessionCacheKey(cache, translationCacheKey(requestedEngine, autoFallback, concreteSource, target, text), entry);
  }
  if (entry.actualEngine !== requestedEngine) {
    writeSessionCacheKey(cache, translationCacheKey(entry.actualEngine, autoFallback, requestedSource, target, text), entry);
    if (concreteSource) {
      writeSessionCacheKey(cache, translationCacheKey(entry.actualEngine, autoFallback, concreteSource, target, text), entry);
    }
  }
}

function screenshotMediaUrl(id: string): string {
  const base = typeof window !== 'undefined'
    && window.location.protocol === 'http:'
    && window.location.hostname.endsWith('.localhost')
    ? 'http://nami-media.localhost'
    : 'nami-media://localhost';
  return `${base}/translation-screenshot/${encodeURIComponent(id)}`;
}

function expandOutput(output: TranslationOutput, mapping?: TargetMapping): TranslationOutput {
  if (!mapping) return output;
  const translations = Array<string>(mapping.totalTargets).fill('');
  const targetEngines: Engine[] = Array<Engine>(mapping.totalTargets).fill(output.translation.engine);
  mapping.slotIndices.forEach((slotIndex, mappedIndex) => {
    translations[slotIndex] = output.translations[mappedIndex] ?? '';
    targetEngines[slotIndex] = output.translation.targetEngines?.[mappedIndex] ?? output.translation.engine;
  });
  return {
    ...output,
    targetLanguages: mapping.targetLanguages,
    translations,
    translation: {
      ...output.translation,
      targetEngines,
    },
  };
}

function expandPartial(partial: PartialTranslation, mapping?: TargetMapping): PartialTranslation {
  if (!mapping) return partial;
  const translations = Array<string>(mapping.totalTargets).fill('');
  const errors = Array<string | null>(mapping.totalTargets).fill(null);
  mapping.slotIndices.forEach((slotIndex, mappedIndex) => {
    translations[slotIndex] = partial.translations[mappedIndex] ?? '';
    errors[slotIndex] = partial.errors[mappedIndex] ?? null;
  });
  return { ...partial, translations, errors };
}

export function Translation({ t, snapshot, command, native, activity }: ViewProps) {
  const [draft, setDraft] = useState('');
  const [draftRevision, setDraftRevision] = useState(0);
  const [source, setSource] = useState(snapshot.translationPreferences.sourceLanguage);
  const [detectedSource, setDetectedSource] = useState<string | null>(null);
  const [primary, setPrimary] = useState(snapshot.translationPreferences.primaryLanguage);
  const [secondary, setSecondary] = useState(snapshot.translationPreferences.secondaryLanguage);
  const [activeItem, setActiveItemState] = useState<ResultItem>('primary');
  const activeItemRef = useRef<ResultItem>('primary');
  function setActiveItem(next: ResultItem) {
    activeItemRef.current = next;
    setActiveItemState(next);
  }
  const [sessionEngine, setSessionEngine] = useState<Engine | null>(null);
  const [debouncePending, setDebouncePending] = useState(false);
  const [notice, setNotice] = useState<'inputLimit' | null>(null);
  const [serviceError, setServiceError] = useState<string | null>(null);
  const [serviceErrorKind, setServiceErrorKind] = useState<'permission_required' | null>(null);
  const [announcement, setAnnouncement] = useState('');
  const [partial, setPartial] = useState<PartialTranslation | null>(null);
  const [retrying, setRetrying] = useState(false);
  const [failedRequest, setFailedRequest] = useState<{ request: TranslationRequest; engine: Engine; reuseTargetIndex?: number; mapping?: TargetMapping } | null>(null);
  const [partialEngine, setPartialEngine] = useState<Engine | null>(null);
  const [standalonePending, setStandalonePending] = useState(0);
  const [popup, setPopup] = useState<Popup | null>(null);
  const [contextMenu, setContextMenu] = useState<{ item: ResultItem; x: number; y: number } | null>(null);
  const [feedback, setFeedback] = useState<ClipboardFeedbackNotice | null>(null);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [shortcutsClosing, setShortcutsClosing] = useState(false);
  const [cachedResults, setCachedResults] = useState<string[]>([]);
  const [completedOutputState, setCompletedOutputState] = useState<TranslationOutput | null>(null);
  const [hasResultsSession, setHasResultsSession] = useState(false);
  const [pendingSlots, setPendingSlots] = useState<[boolean, boolean]>([false, false]);
  const [screenshot, setScreenshot] = useState<ScreenshotSession | null>(null);
  const [enlargingScreenshot, setEnlargingScreenshot] = useState(false);

  const requestRevision = useRef(0);
  const sessionCache = useRef(new Map<string, CachedTargetEntry>());
  const backendOutputSynced = useRef(true);
  const copyPasteRevision = useRef(0);
  const copyKeydownHandled = useRef(false);
  const feedbackSeq = useRef(0);
  const feedbackEpoch = useRef(0);
  const mounted = useRef(true);
  const focusResultOnReady = useRef(false);
  const enlargingScreenshotRef = useRef(false);
  const screenshotRef = useRef<ScreenshotSession | null>(null);
  screenshotRef.current = screenshot;
  const isScreenshotMode = screenshot !== null;
  const isScreenshotModeRef = useRef(isScreenshotMode);
  isScreenshotModeRef.current = isScreenshotMode;
  const visibleResultItems = isScreenshotMode ? SCREENSHOT_RESULT_ITEMS : TEXT_RESULT_ITEMS;
  const visibleResultItemsRef = useRef(visibleResultItems);
  visibleResultItemsRef.current = visibleResultItems;
  const copyingParts = useRef(new Set<ResultItem>());
  const completedOutput = useRef<TranslationOutput | null>(null);
  const partialTicket = useRef<{ id: string; request: TranslationRequest; pending: boolean; mapping?: TargetMapping } | null>(null);
  const activeRunReleases = useRef(new Set<() => void>());
  const pendingLanguageInFlight = useRef<{ source: number; primary: number; secondary: number }>({ source: 0, primary: 0, secondary: 0 });
  const cancellation = useRef<Promise<unknown>>(Promise.resolve());
  const debounceTimer = useRef<number | null>(null);
  const shortcutsCloseTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const announceTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const announceFrame = useRef(0);
  const announcementRef = useRef('');
  const outsideSwallower = useRef<ReturnType<typeof createOutsideInteractionSwallower> | null>(null);
  if (!outsideSwallower.current) outsideSwallower.current = createOutsideInteractionSwallower();
  const pendingAfterComposition = useRef(false);
  const userPickedItem = useRef(false);
  const overlayDismissedAt = useRef(-Infinity);
  const lastSlotMapping = useRef<TargetMapping | undefined>(undefined);
  const receiveSelection = useRef<(context: SelectionTakeContext) => void>(() => {});
  const receiveScreenshotOcr = useRef<(payload: ScreenshotOcrReadyPayload) => void>(() => {});
  const input = useRef<HTMLTextAreaElement>(null);
  const resultsList = useRef<HTMLDivElement>(null);
  const shortcutsButton = useRef<HTMLButtonElement>(null);
  const shortcutsPanel = useRef<HTMLDivElement>(null);
  const detailList = useRef<HTMLDivElement>(null);
  const detailPinned = useRef<HTMLDivElement>(null);
  const composing = useRef(false);
  const normalizedCaret = useRef<number | null>(null);
  const sourceDrag = useRef<{
    active: boolean;
    moved: boolean;
    taken: boolean;
    anchor: number;
    startPointer: number;
    pointer: number;
    frame: number;
    font: string | null;
    paddingLeft: number | null;
  }>({
    active: false,
    moved: false,
    taken: false,
    anchor: 0,
    startPointer: 0,
    pointer: 0,
    frame: 0,
    font: null,
    paddingLeft: null,
  });
  const sourceRef = useRef(source);
  const primaryRef = useRef(primary);
  const secondaryRef = useRef(secondary);
  const draftRef = useRef(draft);
  const sessionEngineRef = useRef(sessionEngine);
  const preferencesRef = useRef(snapshot.translationPreferences);
  const lastBroadcast = useRef(snapshot.translationPreferences);
  const applyPreferences = useRef<(preferences: TranslationPreferences) => void>(() => {});
  sourceRef.current = source;
  primaryRef.current = primary;
  secondaryRef.current = secondary;
  draftRef.current = draft;
  sessionEngineRef.current = sessionEngine;
  preferencesRef.current = snapshot.translationPreferences;

  function updateDraft(next: string) {
    if (next !== draftRef.current) {
      setDraftRevision((revision) => revision + 1);
    }
    draftRef.current = next;
    setDraft(next);
  }

  const state = snapshot.window;
  const standaloneVisible = state.standaloneTranslationVisible;
  const standaloneVisibleRef = useRef(standaloneVisible);
  standaloneVisibleRef.current = standaloneVisible;
  const reduceMotion = useReducedMotion();
  const capabilities = snapshot.capabilities;
  const mac = capabilities.platform === 'macos';

  function clearFeedback() {
    ++feedbackEpoch.current;
    setFeedback(null);
  }

  const showFeedback = useCallback((kind: ClipboardFeedbackKind, expectedEpoch?: number) => {
    if (!mounted.current || !standaloneVisibleRef.current) return;
    if (expectedEpoch !== undefined && feedbackEpoch.current !== expectedEpoch) return;
    setFeedback({ kind, seq: ++feedbackSeq.current });
  }, []);

  const handleFeedbackExpired = useCallback((seq: number) => {
    setFeedback((current) => (current?.seq === seq ? null : current));
  }, []);

  function focusResultRow(item: ResultItem = activeItemRef.current): boolean {
    const row = resultsList.current?.querySelector<HTMLButtonElement>(`.translation-result-row[data-item="${item}"]`);
    if (row && !row.closest('[hidden], [inert]')) {
      row.focus({ preventScroll: true });
      return true;
    }
    return false;
  }

  function restoreStandaloneFocus(item: ResultItem = activeItemRef.current) {
    if (focusResultRow(item)) return;
    input.current?.focus({ preventScroll: true });
  }

  function clearAnnouncement() {
    window.clearTimeout(announceTimer.current);
    announceTimer.current = undefined;
    cancelAnimationFrame(announceFrame.current);
    announceFrame.current = 0;
    announcementRef.current = '';
    setAnnouncement('');
  }

  function announce(message: string) {
    window.clearTimeout(announceTimer.current);
    announceTimer.current = undefined;
    cancelAnimationFrame(announceFrame.current);
    announceFrame.current = 0;
    const scheduleClear = () => {
      announceTimer.current = window.setTimeout(() => {
        announceTimer.current = undefined;
        announcementRef.current = '';
        setAnnouncement('');
      }, 1600);
    };
    if (announcementRef.current === message) {
      announcementRef.current = '';
      setAnnouncement('');
      announceFrame.current = requestAnimationFrame(() => {
        announceFrame.current = 0;
        announcementRef.current = message;
        setAnnouncement(message);
        scheduleClear();
      });
      return;
    }
    announcementRef.current = message;
    setAnnouncement(message);
    scheduleClear();
  }

  function closeShortcuts(immediate = false) {
    if (shortcutsOpen) overlayDismissedAt.current = Date.now();
    window.clearTimeout(shortcutsCloseTimer.current);
    shortcutsCloseTimer.current = undefined;
    if (immediate || reduceMotion) {
      setShortcutsOpen(false);
      setShortcutsClosing(false);
      return;
    }
    setShortcutsOpen(false);
    setShortcutsClosing(true);
    shortcutsCloseTimer.current = window.setTimeout(() => {
      shortcutsCloseTimer.current = undefined;
      setShortcutsClosing(false);
    }, SHORTCUTS_CLOSE_MS);
  }

  function openShortcuts() {
    outsideSwallower.current?.clear();
    window.clearTimeout(shortcutsCloseTimer.current);
    shortcutsCloseTimer.current = undefined;
    setPopup(null);
    setContextMenu(null);
    setShortcutsClosing(false);
    setShortcutsOpen(true);
  }

  function closePopup(immediate = true) {
    if (popup !== null || contextMenu !== null) overlayDismissedAt.current = Date.now();
    setPopup(null);
    setContextMenu(null);
    if (shortcutsOpen || shortcutsClosing) closeShortcuts(immediate);
  }

  function handlePopupOpenChange(target: Popup, open: boolean) {
    if (open) {
      closeShortcuts(true);
      setContextMenu(null);
      setPopup(target);
    } else if (popup === target) {
      overlayDismissedAt.current = Date.now();
      setPopup(null);
    }
  }

  const actionResetKey = `${standaloneVisible}:${activeItem}:${draftRevision}:${screenshot?.id ?? ''}`;
  const actionLock = useRef<{
    running: string | null;
    locked: string | null;
    generation: number;
    lastReset: string;
    timer: ReturnType<typeof setTimeout> | undefined;
  }>({
    running: null,
    locked: null,
    generation: 0,
    lastReset: actionResetKey,
    timer: undefined,
  });

  useEffect(() => {
    const lock = actionLock.current;
    if (lock.lastReset !== actionResetKey) {
      lock.lastReset = actionResetKey;
      ++lock.generation;
      lock.running = null;
      lock.locked = null;
      clearTimeout(lock.timer);
      lock.timer = undefined;
    }
  }, [actionResetKey]);

  useEffect(() => () => {
    const lock = actionLock.current;
    ++lock.generation;
    clearTimeout(lock.timer);
    lock.timer = undefined;
  }, []);

  async function runAction(key: string, action: () => Promise<boolean>): Promise<void> {
    const lock = actionLock.current;
    if (lock.running === key || lock.locked === key) return;
    lock.running = key;
    const current = lock.generation;
    let result = false;
    try {
      result = await action();
    } finally {
      if (lock.running === key) lock.running = null;
    }
    if (lock.generation === current && result) {
      lock.locked = key;
      clearTimeout(lock.timer);
      lock.timer = setTimeout(() => {
        lock.timer = undefined;
        if (lock.locked === key) lock.locked = null;
      }, 1000);
    }
  }

  const autoFallback = snapshot.translationPreferences.autoFallback ?? true;
  const effectiveEngine: Engine = sessionEngine ?? snapshot.translationEngine;
  const sourceSupported = supportsLanguageWithFallback(effectiveEngine, 'source', source, autoFallback, capabilities.appleTranslation);
  const primarySupported = supportsLanguageWithFallback(effectiveEngine, 'target', primary, autoFallback, capabilities.appleTranslation);
  const secondarySupported = supportsLanguageWithFallback(effectiveEngine, 'target', secondary, autoFallback, capabilities.appleTranslation);
  const activeItemSupported = activeItem === 'image'
    ? true
    : activeItem === 'source'
      ? sourceSupported
      : activeItem === 'secondary'
        ? sourceSupported && secondarySupported
        : sourceSupported && primarySupported;

  const shortcutBinding = (action: ShortcutAction) => {
    const preferences = preferencesRef.current;
    return translationShortcutEnabled(preferences, action) ? preferences.shortcuts[action] : null;
  };
  const primaryPressed = (event: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey'>) => capabilities.primaryModifier === 'meta' ? event.metaKey : event.ctrlKey;

  const sourceLabel = `${languageName(source === 'auto' && detectedSource ? detectedSource : source, t)}${sourceSupported ? '' : ` (${t('languageUnavailable')})`}`;
  const primaryLabel = `${languageName(primary, t)}${primarySupported ? '' : ` (${t('languageUnavailable')})`}`;
  const secondaryLabel = `${languageName(secondary, t)}${secondarySupported ? '' : ` (${t('languageUnavailable')})`}`;

  function clearDebounce() {
    if (debounceTimer.current !== null) {
      window.clearTimeout(debounceTimer.current);
      debounceTimer.current = null;
    }
    pendingAfterComposition.current = false;
    setDebouncePending(false);
  }

  function scheduleAutoTranslate(nextDraft: string) {
    clearDebounce();
    if (!nextDraft.trim()) return;
    setDebouncePending(true);
    if (composing.current) {
      pendingAfterComposition.current = true;
      return;
    }
    debounceTimer.current = window.setTimeout(() => {
      debounceTimer.current = null;
      setDebouncePending(false);
      if (!standaloneVisibleRef.current || composing.current) return;
      const latest = draftRef.current;
      if (!latest.trim()) return;
      void translateText(latest, sourceRef.current, [primaryRef.current, secondaryRef.current]);
    }, AUTO_TRANSLATE_DELAY_MS);
  }

  useEffect(() => {
    ++copyPasteRevision.current;
  }, [draft, cachedResults, partial?.id, standaloneVisible, screenshot?.id]);

  useEffect(() => {
    detailList.current?.scrollTo(0, 0);
  }, [activeItem, draft, cachedResults, partial?.id, standaloneVisible, screenshot?.id]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      ++copyPasteRevision.current;
      ++feedbackEpoch.current;
      outsideSwallower.current?.clear();
      window.clearTimeout(shortcutsCloseTimer.current);
      window.clearTimeout(announceTimer.current);
      cancelAnimationFrame(announceFrame.current);
      if (debounceTimer.current !== null) {
        window.clearTimeout(debounceTimer.current);
        debounceTimer.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let latestPresentation = 0;
    const take = async () => {
      const context = await invoke<SelectionTakeContext | null>('selection_take');
      if (disposed || !context) return;
      if (context.presentationId !== undefined) {
        if (context.presentationId <= latestPresentation) return;
        latestPresentation = context.presentationId;
      }
      flushSync(() => receiveSelection.current(context));
      if (context.presentationId !== undefined) await invoke('selection_present', { presentationId: context.presentationId });
    };
    const remove = listen('selection_ready', () => { void take().catch(() => setServiceError(t('selectionReadError'))); });
    if (capabilities.selection || capabilities.screenshotTranslation) {
      void remove.then(take).catch(() => { if (!disposed) setServiceError(t('selectionReadError')); });
    }
    return () => { disposed = true; void remove.then((unlisten) => unlisten()); };
  }, [native, capabilities.selection, capabilities.screenshotTranslation]);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const remove = listen<ScreenshotOcrReadyPayload>('translation_screenshot_ocr_ready', ({ payload }) => {
      if (!disposed && payload) {
        receiveScreenshotOcr.current(payload);
      }
    });
    return () => { disposed = true; void remove.then((unlisten) => unlisten()); };
  }, [native]);

  const previousGlobalEngine = useRef(snapshot.translationEngine);
  useEffect(() => {
    if (previousGlobalEngine.current === snapshot.translationEngine) return;
    previousGlobalEngine.current = snapshot.translationEngine;
    completedOutput.current = null;
    setCompletedOutputState(null);
    setSessionEngine(null);
    sessionEngineRef.current = null;
    clearDebounce();
    cancelRequest();
    setCachedResults([]);
    setServiceError(null);
    setServiceErrorKind(null);
    setDetectedSource(null);
    if (standaloneVisibleRef.current && draftRef.current.trim()) {
      userPickedItem.current = true;
      void translateText(draftRef.current, sourceRef.current, [primaryRef.current, secondaryRef.current], undefined, undefined, snapshot.translationEngine);
    }
  }, [snapshot.translationEngine]);

  const wasStandaloneVisible = useRef(standaloneVisible);
  useEffect(() => {
    if (wasStandaloneVisible.current && !standaloneVisible) {
      clearDebounce();
      cancelRequest();
      clearAnnouncement();
      clearFeedback();
      focusResultOnReady.current = false;
      setSessionEngine(null);
      sessionEngineRef.current = null;
      sessionCache.current.clear();
      backendOutputSynced.current = true;
      setHasResultsSession(false);
      setPendingSlots([false, false]);
      userPickedItem.current = false;
      overlayDismissedAt.current = -Infinity;
      screenshotRef.current = null;
      isScreenshotModeRef.current = false;
      setScreenshot(null);
      setActiveItem('primary');
    }
    wasStandaloneVisible.current = standaloneVisible;
  }, [standaloneVisible]);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const remove = listen<TranslationPreferences>('translation_preferences_changed', ({ payload }) => {
      if (!disposed) applyPreferences.current(payload);
    });
    return () => { disposed = true; void remove.then((unlisten) => unlisten()); };
  }, [native]);

  useEffect(() => {
    if (standaloneVisible) restoreStandaloneFocus();
  }, [standaloneVisible, state.standaloneFocus]);

  useLayoutEffect(() => {
    if (normalizedCaret.current === null) return;
    input.current?.setSelectionRange(normalizedCaret.current, normalizedCaret.current);
    normalizedCaret.current = null;
  }, [draft]);

  useEffect(() => {
    setPopup(null);
    setContextMenu(null);
    window.clearTimeout(shortcutsCloseTimer.current);
    shortcutsCloseTimer.current = undefined;
    setShortcutsOpen(false);
    setShortcutsClosing(false);
  }, [snapshot.locale, state.clipboardWidth, standaloneVisible]);
  useEffect(() => () => {
    const drag = sourceDrag.current;
    drag.active = false;
    drag.font = null;
    drag.paddingLeft = null;
    cancelAnimationFrame(drag.frame);
  }, []);
  useEffect(() => {
    const close = () => {
      setPopup(null);
      setContextMenu(null);
      window.clearTimeout(shortcutsCloseTimer.current);
      shortcutsCloseTimer.current = undefined;
      setShortcutsOpen(false);
      setShortcutsClosing(false);
    };
    window.addEventListener('blur', close);
    window.addEventListener('resize', close);
    window.addEventListener('nami:window-moved', close);
    return () => { window.removeEventListener('blur', close); window.removeEventListener('resize', close); window.removeEventListener('nami:window-moved', close); };
  }, []);
  useLayoutEffect(() => {
    if (shortcutsOpen) shortcutsPanel.current?.focus({ preventScroll: true });
  }, [shortcutsOpen]);
  useEffect(() => {
    if (!shortcutsOpen) return;
    const onOutside = (event: globalThis.PointerEvent) => {
      const target = event.target as Node | null;
      if (target && (shortcutsPanel.current?.contains(target) || shortcutsButton.current?.contains(target))) return;
      event.preventDefault();
      event.stopPropagation();
      outsideSwallower.current?.swallow();
      closeShortcuts();
      restoreStandaloneFocus();
    };
    document.addEventListener('pointerdown', onOutside, true);
    return () => document.removeEventListener('pointerdown', onOutside, true);
  }, [shortcutsOpen, reduceMotion]);

  function stepSourceDrag() {
    const field = input.current;
    const drag = sourceDrag.current;
    if (!drag.active || !field) return;
    const rect = field.getBoundingClientRect();
    if (!drag.taken && drag.moved && sourceDragDelta(drag.pointer, rect.left, rect.right) !== 0) {
      drag.taken = true;
      drag.anchor = field.selectionDirection === 'backward' ? field.selectionEnd : field.selectionStart;
    }
    if (drag.taken) {
      const font = drag.font ?? '';
      const paddingLeft = drag.paddingLeft ?? 0;
      dragSourceSelection(field, {
        pointerX: drag.pointer, left: rect.left, right: rect.right,
        paddingLeft,
        anchor: drag.anchor, width: (prefix) => sourcePrefixWidth(font, prefix),
      });
    }
    drag.frame = requestAnimationFrame(stepSourceDrag);
  }

  function beginSourceDrag(event: PointerEvent<HTMLTextAreaElement>) {
    if (event.button !== 0 || event.detail > 1 || composing.current) return;
    const drag = sourceDrag.current;
    const style = getComputedStyle(event.currentTarget);
    drag.active = true; drag.moved = false; drag.taken = false; drag.startPointer = event.clientX; drag.pointer = event.clientX;
    drag.font = style.font || `${style.fontSize} ${style.fontFamily}`;
    drag.paddingLeft = Number.parseFloat(style.paddingLeft) || 0;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    cancelAnimationFrame(drag.frame);
    drag.frame = requestAnimationFrame(stepSourceDrag);
  }

  function moveSourceDrag(event: PointerEvent<HTMLTextAreaElement>) {
    const drag = sourceDrag.current;
    if (!drag.active) return;
    drag.pointer = event.clientX;
    if (!drag.moved && Math.abs(event.clientX - drag.startPointer) >= SOURCE_DRAG_MOVE_THRESHOLD) {
      drag.moved = true;
    }
    if (drag.taken) event.preventDefault();
  }

  function stopSourceDrag(field?: HTMLTextAreaElement, pointerId?: number) {
    const drag = sourceDrag.current;
    if (!drag.active) return;
    drag.active = false; drag.moved = false; drag.font = null; drag.paddingLeft = null;
    cancelAnimationFrame(drag.frame);
    if (pointerId !== undefined) field?.releasePointerCapture?.(pointerId);
  }

  function discardRequestView() {
    ++requestRevision.current;
    activeRunReleases.current.forEach((release) => release());
    activeRunReleases.current.clear();
    partialTicket.current = null;
    setPartial(null);
    setRetrying(false);
    setFailedRequest(null);
    setPartialEngine(null);
    setPendingSlots([false, false]);
  }

  function cancelRequest(clearSession = false) {
    const hasBackendWork = activeRunReleases.current.size > 0 || partialTicket.current !== null;
    discardRequestView();
    if (native && (hasBackendWork || clearSession)) {
      cancellation.current = cancellation.current
        .then(() => invoke('translation_cancel', clearSession ? { scope: 'standalone', clearSession: true } : { scope: 'standalone' }))
        .catch(() => {});
    }
  }

  function maybeSmartSelectTarget(detected: string | null) {
    if (userPickedItem.current || sourceRef.current !== 'auto' || !detected) return;
    if (detected === 'auto' || detected === 'und' || detected === 'mul') return;
    if (detected === primaryRef.current && detected !== secondaryRef.current) {
      setActiveItem('secondary');
    } else if (detected === secondaryRef.current && detected !== primaryRef.current) {
      setActiveItem('primary');
    }
  }

  async function translateText(
    text: string,
    sourceLanguage: string,
    targetLanguages: string[],
    reuse?: TranslationOutput,
    refreshTarget?: number,
    engineOverride?: Engine,
  ) {
    cancelRequest();
    const targetEngine = engineOverride ?? sessionEngineRef.current ?? snapshot.translationEngine;
    const fallbackEnabled = preferencesRef.current.autoFallback ?? true;
    const cache = sessionCache.current;
    const cachedHits: (CachedTargetEntry | undefined)[] = targetLanguages.map((target, index) => {
      const cacheHit = readSessionCache(cache, targetEngine, fallbackEnabled, sourceLanguage, target, text);
      if (cacheHit) return cacheHit;
      if (
        index !== refreshTarget
        && reuse?.text === text
        && reuse.translation.requestedSource === sourceLanguage
        && (reuse.translation.targetEngines?.[index] ?? reuse.translation.engine) === targetEngine
        && reuse.translation.strategyVersion === TRANSLATION_STRATEGY_VERSION
        && reuse.targetLanguages[index] === target
        && reuse.translations[index]
      ) {
        return {
          translatedText: reuse.translations[index],
          actualEngine: reuse.translation.targetEngines?.[index] ?? reuse.translation.engine,
          resolvedSource: reuse.sourceLanguage,
          detections: reuse.translation.detections,
        };
      }
      return undefined;
    });
    const retained = cachedHits.map((hit) => hit?.translatedText ?? '');
    const preservedHit = cachedHits[0] ?? cachedHits.find(Boolean);
    setPopup(null);
    setContextMenu(null);
    setCachedResults(retained);
    setServiceError(null);
    setServiceErrorKind(null);
    setNotice(null);
    if (snapshot.storageError) {
      if (!retained.some(Boolean)) {
        completedOutput.current = null;
        setCompletedOutputState(null);
        setDetectedSource(null);
      }
      return;
    }
    if (!supportsLanguageWithFallback(targetEngine, 'source', sourceLanguage, fallbackEnabled, capabilities.appleTranslation)) {
      completedOutput.current = null;
      setCompletedOutputState(null);
      setDetectedSource(null);
      setHasResultsSession(true);
      return;
    }
    const supportedIndices = targetLanguages.reduce<number[]>((indices, target, index) => {
      if (supportsLanguageWithFallback(targetEngine, 'target', target, fallbackEnabled, capabilities.appleTranslation)) indices.push(index);
      return indices;
    }, []);
    if (supportedIndices.length === 0) {
      completedOutput.current = null;
      setCompletedOutputState(null);
      setDetectedSource(null);
      setHasResultsSession(true);
      return;
    }
    if (!inputWithinLimits(text)) {
      completedOutput.current = null;
      setCompletedOutputState(null);
      setDetectedSource(null);
      setNotice('inputLimit');
      return;
    }

    const fullTargets = supportedIndices.length === targetLanguages.length;
    const mapping = fullTargets ? undefined : { totalTargets: targetLanguages.length, targetLanguages, slotIndices: supportedIndices };
    const missingSupportedIndices = supportedIndices.filter((index) => !cachedHits[index]);
    if (missingSupportedIndices.length === 0) {
      const resolvedSource = preservedHit?.resolvedSource ?? sourceLanguage;
      const detections = preservedHit?.detections ?? [];
      const targetEngines: Engine[] = targetLanguages.map((_, index) => cachedHits[index]?.actualEngine ?? targetEngine);
      const firstSupportedEngine = targetEngines[supportedIndices[0]] ?? targetEngine;
      const uniformEngine = supportedIndices.every((index) => targetEngines[index] === firstSupportedEngine);
      const syntheticOutput: TranslationOutput = {
        id: `cached:${requestRevision.current}`,
        text,
        sourceLanguage: resolvedSource,
        translation: {
          requestedSource: sourceLanguage,
          engine: uniformEngine ? firstSupportedEngine : targetEngine,
          ...(uniformEngine ? {} : { targetEngines }),
          strategyVersion: TRANSLATION_STRATEGY_VERSION,
          detections,
        },
        targetLanguages: [...targetLanguages],
        translations: retained,
      };
      lastSlotMapping.current = mapping;
      backendOutputSynced.current = false;
      completedOutput.current = syntheticOutput;
      setCompletedOutputState(syntheticOutput);
      partialTicket.current = null;
      setPartial(null);
      setPendingSlots([false, false]);
      const resolved = resolvedSource === 'auto' ? null : resolvedSource;
      setDetectedSource(resolved);
      maybeSmartSelectTarget(resolved);
      setHasResultsSession(true);
      return;
    }

    if (!retained.some(Boolean)) {
      completedOutput.current = null;
      setCompletedOutputState(null);
    }
    if (preservedHit && sourceLanguage === 'auto') {
      setDetectedSource(preservedHit.resolvedSource === 'auto' ? null : preservedHit.resolvedSource);
    } else {
      setDetectedSource(null);
    }
    if (!native) {
      setServiceError(t('openNamiToTranslate'));
      setServiceErrorKind(null);
      setHasResultsSession(true);
      return;
    }
    const revision = requestRevision.current;
    let counted = true;
    const releasePending = () => {
      if (!counted) return;
      counted = false;
      setStandalonePending((count) => Math.max(0, count - 1));
    };
    activeRunReleases.current.add(releasePending);
    setStandalonePending((count) => count + 1);
    setPendingSlots([
      missingSupportedIndices.includes(0),
      missingSupportedIndices.includes(1),
    ]);
    await cancellation.current;
    if (requestRevision.current !== revision) {
      activeRunReleases.current.delete(releasePending);
      releasePending();
      return;
    }
    lastSlotMapping.current = mapping;
    const reuseIndex = fullTargets && missingSupportedIndices.length === 1
      ? (refreshTarget ?? missingSupportedIndices[0])
      : undefined;
    await runTranslation(
      { text, source: sourceLanguage, targets: supportedIndices.map((index) => targetLanguages[index]) },
      revision,
      {
        ...(reuseIndex !== undefined ? { reuseTargetIndex: reuseIndex } : {}),
        ...(targetEngine !== snapshot.translationEngine ? { retryEngine: targetEngine } : {}),
      },
      mapping,
      releasePending,
    );
  }

  async function runTranslation(
    request: TranslationRequest,
    revision: number,
    options: { retryId?: string; retryEngine?: Engine; reuseTargetIndex?: number },
    mapping?: TargetMapping,
    existingRelease?: () => void,
  ) {
    const engine = options.retryEngine ?? (options.retryId ? partialEngine : null) ?? sessionEngineRef.current ?? snapshot.translationEngine;
    const fallbackEnabled = preferencesRef.current.autoFallback ?? true;
    let releasePending = existingRelease;
    if (!releasePending) {
      let counted = true;
      releasePending = () => {
        if (!counted) return;
        counted = false;
        setStandalonePending((count) => Math.max(0, count - 1));
      };
      activeRunReleases.current.add(releasePending);
      setStandalonePending((count) => count + 1);
    }
    try {
      const result = await invoke<TranslationOutput | { partial: PartialTranslation }>('translation_run', { ...request, scope: 'standalone', ...options });
      if (requestRevision.current !== revision) return;
      if ('partial' in result) {
        const expanded = expandPartial(result.partial, mapping);
        const fullTargets = mapping?.targetLanguages ?? request.targets;
        fullTargets.forEach((target, index) => {
          if (!expanded.errors[index] && expanded.translations[index]) {
            cacheTargetEntry(sessionCache.current, engine, fallbackEnabled, request.source, target, request.text, {
              translatedText: expanded.translations[index],
              actualEngine: engine,
              resolvedSource: expanded.sourceLanguage,
              detections: [],
            });
          }
        });
        backendOutputSynced.current = true;
        completedOutput.current = null;
        setCompletedOutputState(null);
        partialTicket.current = { id: result.partial.id, request, pending: false, mapping };
        setPartial(expanded);
        setPartialEngine(engine);
        setCachedResults(expanded.translations);
        setHasResultsSession(true);
        const resolved = expanded.sourceLanguage === 'auto' ? null : expanded.sourceLanguage;
        setDetectedSource(resolved);
        maybeSmartSelectTarget(resolved);
      } else {
        const expanded = expandOutput(result, mapping);
        expanded.targetLanguages.forEach((target, index) => {
          const translatedText = expanded.translations[index];
          if (translatedText) {
            const actualEngine = expanded.translation.targetEngines?.[index] ?? expanded.translation.engine;
            cacheTargetEntry(sessionCache.current, engine, fallbackEnabled, request.source, target, request.text, {
              translatedText,
              actualEngine,
              resolvedSource: expanded.sourceLanguage,
              detections: expanded.translation.detections,
            });
          }
        });
        backendOutputSynced.current = true;
        completedOutput.current = expanded;
        setCompletedOutputState(expanded);
        partialTicket.current = null;
        setPartial(null);
        setCachedResults(expanded.translations);
        setHasResultsSession(true);
        const resolved = expanded.sourceLanguage === 'auto' ? null : expanded.sourceLanguage;
        setDetectedSource(resolved);
        maybeSmartSelectTarget(resolved);
      }
    } catch (error) {
      if (requestRevision.current === revision && String(error) !== 'cancelled') {
        if (options.retryId) {
          const message = String(error);
          setPartial((current) => {
            if (!current || current.id !== options.retryId) return current;
            return {
              ...current,
              errors: current.errors.map((slotError) => (slotError ? message : null)),
            };
          });
        } else {
          setServiceError(String(error));
          setServiceErrorKind(null);
          setFailedRequest({ request, engine, reuseTargetIndex: options.reuseTargetIndex, mapping });
          setHasResultsSession(true);
        }
      }
    } finally {
      if (requestRevision.current === revision) {
        if (options.retryId || options.retryEngine) {
          if (partialTicket.current) partialTicket.current.pending = false;
          setRetrying(false);
        }
        setPendingSlots([false, false]);
      }
      activeRunReleases.current.delete(releasePending);
      releasePending();
    }
  }

  const currentRetryEngine = partialEngine ?? failedRequest?.engine;
  const retryRequest = partial ? partialTicket.current?.request : failedRequest?.request;
  const retryServices = translationRecoveryServices({
    autoFallback,
    appleAvailable: capabilities.appleTranslation,
    currentEngine: currentRetryEngine,
    source: retryRequest?.source,
    targets: retryRequest?.targets,
    partialErrors: partial?.errors,
    slotIndices: partialTicket.current?.mapping?.slotIndices,
  });

  function retryTranslation(engine?: Engine) {
    const ticket = partialTicket.current;
    if (retrying || snapshot.storageError) return;
    if (ticket && ticket.id === partial?.id && !ticket.pending) {
      ticket.pending = true;
      focusResultOnReady.current = true;
      setRetrying(true); setServiceError(null); setServiceErrorKind(null);
      setPendingSlots([Boolean(partial?.errors[0]), Boolean(partial?.errors[1])]);
      restoreStandaloneFocus();
      void runTranslation(ticket.request, ++requestRevision.current, { retryId: ticket.id, ...(engine ? { retryEngine: engine } : {}) }, ticket.mapping);
    } else if (failedRequest) {
      const targetEngine = engine ?? failedRequest.engine;
      focusResultOnReady.current = true;
      if (engine && engine !== failedRequest.engine && draftRef.current.trim()) {
        const fullTargets = [primaryRef.current, secondaryRef.current];
        const nextSource = supportsLanguage(targetEngine, 'source', sourceRef.current) ? sourceRef.current : 'auto';
        const nextSupportedTargets = fullTargets.filter((target) => supportsLanguage(targetEngine, 'target', target));
        const targetsChanged = failedRequest.mapping !== undefined
          || nextSource !== failedRequest.request.source
          || nextSupportedTargets.length !== failedRequest.request.targets.length
          || nextSupportedTargets.some((target, index) => target !== failedRequest.request.targets[index]);
        if (targetsChanged) {
          setSessionEngine(targetEngine);
          sessionEngineRef.current = targetEngine;
          if (nextSource !== sourceRef.current) {
            sourceRef.current = nextSource;
            setSource(nextSource);
          }
          restoreStandaloneFocus();
          void translateText(draftRef.current, nextSource, fullTargets, undefined, undefined, targetEngine);
          return;
        }
      }
      setRetrying(true); setServiceError(null); setServiceErrorKind(null); setFailedRequest(null);
      setPendingSlots(
        failedRequest.reuseTargetIndex !== undefined
          ? [failedRequest.reuseTargetIndex === 0, failedRequest.reuseTargetIndex === 1]
          : [true, true],
      );
      if (engine) {
        setSessionEngine(engine);
        sessionEngineRef.current = engine;
      }
      restoreStandaloneFocus();
      void runTranslation(failedRequest.request, ++requestRevision.current, {
        retryEngine: targetEngine,
        ...(failedRequest.reuseTargetIndex !== undefined ? { reuseTargetIndex: failedRequest.reuseTargetIndex } : {}),
      }, failedRequest.mapping);
    }
  }

  const languagePackAction = (error: string | null | undefined) => !autoFallback && capabilities.appleTranslation && appleLanguagePackMissing(error) &&
    <button type="button" onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button>;
  const retryElsewhere = retryServices.map(({ code, retry }) => <button key={code} type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation(code)}>
    {t(retry)}
  </button>);
  const renderRetryHint = (engine?: Engine) => (
    <div className="translation-retry-hint" data-tauri-drag-region="false">
      <span>{t('translationRetryHintPrefix')}</span>
      <button
        type="button"
        className="translation-retry-button"
        disabled={retrying || !!snapshot.storageError}
        onClick={() => retryTranslation(engine)}
      >
        {t(retrying ? 'translationRetrying' : 'retry')}
      </button>
      <span>{t('translationRetryHintMiddle')}</span>
      <kbd className="translation-retry-keycap">Space</kbd>
      <span>{t('translationRetryHintSuffix')}</span>
    </div>
  );

  receiveSelection.current = (context) => {
    const wasVisibleScreenshot = standaloneVisibleRef.current && isScreenshotModeRef.current;
    setPopup(null);
    setContextMenu(null);
    clearDebounce();
    clearFeedback();
    completedOutput.current = null;
    setCompletedOutputState(null);
    lastSlotMapping.current = undefined;
    sessionCache.current.clear();
    backendOutputSynced.current = true;
    setHasResultsSession(false);
    cancelRequest();
    normalizedCaret.current = null;
    overlayDismissedAt.current = -Infinity;
    setSessionEngine(null);
    sessionEngineRef.current = null;
    const preferred = preferencesRef.current;
    setSource(preferred.sourceLanguage);
    setDetectedSource(null);
    setPrimary(preferred.primaryLanguage);
    setSecondary(preferred.secondaryLanguage);
    setCachedResults([]);
    setNotice(null);
    sourceRef.current = preferred.sourceLanguage;
    primaryRef.current = preferred.primaryLanguage;
    secondaryRef.current = preferred.secondaryLanguage;

    if (context.screenshot) {
      const nextShot: ScreenshotSession = {
        id: context.screenshot.id,
        width: context.screenshot.width,
        height: context.screenshot.height,
        sizeBytes: context.screenshot.sizeBytes,
        capturedAtMs: context.screenshot.capturedAtMs ?? Date.now(),
        ocrStatus: context.screenshot.ocrStatus,
        ocrError: null,
      };
      screenshotRef.current = nextShot;
      isScreenshotModeRef.current = true;
      setScreenshot(nextShot);
      updateDraft('');
      setServiceError(null);
      setServiceErrorKind(null);
      focusResultOnReady.current = true;
      if (wasVisibleScreenshot) {
        userPickedItem.current = true;
      } else {
        userPickedItem.current = false;
        setActiveItem('primary');
      }
      return;
    }

    screenshotRef.current = null;
    isScreenshotModeRef.current = false;
    setScreenshot(null);
    userPickedItem.current = false;
    focusResultOnReady.current = Boolean(context.text.trim());
    setActiveItem('primary');
    updateDraft(context.text);
    setServiceError(context.error === 'permission_required' ? t('selectionPermissionRequired') : context.error === 'selection_copy_no_change' ? t('selectionCopyDisabled') : context.error ? t('selectionUnavailable') : null);
    setServiceErrorKind(context.error === 'permission_required' ? 'permission_required' : null);
    if (context.text.trim()) {
      void translateText(context.text, preferred.sourceLanguage, [preferred.primaryLanguage, preferred.secondaryLanguage], undefined, undefined, snapshot.translationEngine);
    }
    input.current?.focus({ preventScroll: true });
  };

  receiveScreenshotOcr.current = (payload) => {
    const current = screenshotRef.current;
    if (!current || current.id !== payload.id) return;
    const nextText = typeof payload.text === 'string' ? payload.text : '';
    clearDebounce();
    if (payload.status === 'ready' && nextText.trim()) {
      const nextShot: ScreenshotSession = { ...current, ocrStatus: 'ready', ocrError: null };
      screenshotRef.current = nextShot;
      setScreenshot(nextShot);
      updateDraft(nextText);
      focusResultOnReady.current = document.activeElement !== input.current;
      void translateText(
        nextText,
        sourceRef.current,
        [primaryRef.current, secondaryRef.current],
        undefined,
        undefined,
        sessionEngineRef.current ?? snapshot.translationEngine,
      );
      return;
    }
    cancelRequest();
    const status: ScreenshotOcrStatus = payload.status === 'failed' ? 'failed' : 'empty';
    const nextShot: ScreenshotSession = { ...current, ocrStatus: status, ocrError: payload.error ?? null };
    screenshotRef.current = nextShot;
    setScreenshot(nextShot);
    updateDraft('');
    setCachedResults([]);
    setPartial(null);
    completedOutput.current = null;
    setCompletedOutputState(null);
    setHasResultsSession(true);
  };

  function changeLanguage(side: 'source' | 'primary' | 'secondary', value: string) {
    const current = { source: sourceRef.current, primary: primaryRef.current, secondary: secondaryRef.current };
    if (current[side] === value) return;
    clearDebounce();
    const swapped = (side === 'primary' && value === current.secondary) || (side === 'secondary' && value === current.primary);
    const next = swapped
      ? { source: current.source, primary: current.secondary, secondary: current.primary }
      : { ...current, [side]: value };
    sourceRef.current = next.source;
    primaryRef.current = next.primary;
    secondaryRef.current = next.secondary;
    setSource(next.source);
    setPrimary(next.primary);
    setSecondary(next.secondary);
    const persistSide = side === 'source' ? 'source' : 'target';
    if (value === 'auto' || supportsLanguage(snapshot.translationEngine, persistSide, value)) {
      if (swapped) {
        pendingLanguageInFlight.current.primary += 1;
        pendingLanguageInFlight.current.secondary += 1;
      } else {
        pendingLanguageInFlight.current[side] += 1;
      }
      void command(
        'translation_preferences_set',
        side === 'source' ? { sourceLanguage: value } : side === 'primary' ? { primaryLanguage: value } : { secondaryLanguage: value },
      ).finally(() => {
        if (swapped) {
          pendingLanguageInFlight.current.primary = Math.max(0, pendingLanguageInFlight.current.primary - 1);
          pendingLanguageInFlight.current.secondary = Math.max(0, pendingLanguageInFlight.current.secondary - 1);
        } else {
          pendingLanguageInFlight.current[side] = Math.max(0, pendingLanguageInFlight.current[side] - 1);
        }
      });
    }
    if (side === 'source') setDetectedSource(null);
    if (draftRef.current.trim()) {
      userPickedItem.current = true;
      focusResultOnReady.current = true;
      void translateText(
        draftRef.current,
        next.source,
        [next.primary, next.secondary],
        side === 'source' || swapped ? undefined : completedOutput.current ?? undefined,
        swapped ? undefined : side === 'primary' ? 0 : side === 'secondary' ? 1 : undefined,
      );
    } else {
      cancelRequest();
      completedOutput.current = null;
      setCompletedOutputState(null);
      setCachedResults([]);
      setNotice(null);
      setServiceError(null);
      setServiceErrorKind(null);
    }
  }

  const activeIndex = activeItem === 'secondary' ? 1 : 0;
  const activeEngine: Engine = (activeItem !== 'source' && activeItem !== 'image'
    ? (completedOutputState?.translation.targetEngines?.[activeIndex]
      ?? completedOutputState?.translation.engine
      ?? partialEngine
      ?? failedRequest?.engine)
    : (completedOutputState?.translation.engine
      ?? partialEngine
      ?? failedRequest?.engine)) ?? effectiveEngine;

  function selectEngine(nextEngine: Engine) {
    setPopup(null);
    if (nextEngine === activeEngine && !serviceError && !partial) return;
    clearDebounce();
    const nextSource = supportsLanguage(nextEngine, 'source', sourceRef.current) ? sourceRef.current : 'auto';
    setSessionEngine(nextEngine);
    sessionEngineRef.current = nextEngine;
    if (nextSource !== sourceRef.current) {
      sourceRef.current = nextSource;
      setSource(nextSource);
    }
    if (draftRef.current.trim()) {
      userPickedItem.current = true;
      focusResultOnReady.current = true;
      void translateText(draftRef.current, nextSource, [primaryRef.current, secondaryRef.current], undefined, undefined, nextEngine);
    } else {
      completedOutput.current = null;
      setCompletedOutputState(null);
      setServiceError(null);
      setServiceErrorKind(null);
    }
  }

  function clearDraft() {
    const wasScreenshot = screenshotRef.current !== null;
    const hadSessionData = sessionCache.current.size > 0 || completedOutput.current !== null;
    setContextMenu(null);
    setPopup(null);
    clearFeedback();
    focusResultOnReady.current = false;
    completedOutput.current = null;
    setCompletedOutputState(null);
    lastSlotMapping.current = undefined;
    sessionCache.current.clear();
    backendOutputSynced.current = true;
    setHasResultsSession(false);
    clearDebounce();
    cancelRequest(hadSessionData);
    setServiceError(null);
    setServiceErrorKind(null);
    setDetectedSource(null);
    setNotice(null);
    setCachedResults([]);
    userPickedItem.current = false;
    overlayDismissedAt.current = -Infinity;
    screenshotRef.current = null;
    isScreenshotModeRef.current = false;
    setScreenshot(null);
    setActiveItem('primary');
    updateDraft('');
    if (wasScreenshot) {
      if (native) void invoke('translation_screenshot_clear').catch(() => {});
      queueMicrotask(() => input.current?.focus({ preventScroll: true }));
    } else {
      input.current?.focus({ preventScroll: true });
    }
  }

  function selectResultItem(next: ResultItem) {
    closePopup();
    userPickedItem.current = true;
    focusResultOnReady.current = false;
    if (next !== activeItemRef.current) {
      setActiveItem(next);
    }
    restoreStandaloneFocus(next);
  }

  useLayoutEffect(() => {
    const focused = document.activeElement;
    if (
      focused instanceof HTMLButtonElement
      && focused.classList.contains('translation-result-row')
      && focused.dataset.item !== activeItem
    ) {
      resultsList.current?.querySelector<HTMLButtonElement>(`.translation-result-row[data-item="${activeItem}"]`)?.focus({ preventScroll: true });
    }
  }, [activeItem]);

  function cycleResultItem(delta: 1 | -1) {
    const items = visibleResultItemsRef.current;
    const index = items.indexOf(activeItemRef.current);
    const next = items[(index + delta + items.length) % items.length];
    selectResultItem(next);
  }

  const ocrPending = screenshot?.ocrStatus === 'pending';
  const ocrEmpty = screenshot?.ocrStatus === 'empty';
  const ocrFailed = screenshot?.ocrStatus === 'failed';
  const hasNonEmptyDraft = Boolean(draft.trim());
  const showOcrEmpty = isScreenshotMode && ocrEmpty && !hasNonEmptyDraft;
  const showOcrFailed = isScreenshotMode && ocrFailed && !hasNonEmptyDraft;
  const translating = standalonePending > 0;
  const isWaitingTranslation = ocrPending || retrying || (hasNonEmptyDraft && (translating || debouncePending));
  const hasOutputOrPartial = partial !== null || cachedResults.some((item) => Boolean(item));
  const hasTargetIssueWithDraft = hasNonEmptyDraft && (
    Boolean(serviceError)
    || !sourceSupported
    || !primarySupported
    || !secondarySupported
  );
  const showResultsBody = !ocrPending && (
    hasResultsSession
    || (!isWaitingTranslation && (
      isScreenshotMode
      || (hasNonEmptyDraft && (hasOutputOrPartial || hasTargetIssueWithDraft))
    ))
  );

  const canSwitchDetailLanguage = (showResultsBody || (isWaitingTranslation && hasNonEmptyDraft)) && activeItem !== 'image';

  useEffect(() => {
    if (!canSwitchDetailLanguage) {
      setPopup((current) => (current === 'detailLanguage' ? null : current));
    }
    if (!showResultsBody) {
      setContextMenu(null);
    }
  }, [showResultsBody, canSwitchDetailLanguage]);

  useLayoutEffect(() => {
    if (!standaloneVisible) return;
    if (showResultsBody) {
      if (focusResultOnReady.current) {
        focusResultOnReady.current = false;
        focusResultRow(activeItemRef.current);
      }
      return;
    }
    if (document.activeElement === document.body) {
      input.current?.focus({ preventScroll: true });
    }
  }, [standaloneVisible, showResultsBody, standalonePending]);

  const activeResult = activeItem === 'source' || activeItem === 'image' ? '' : (notice ? '' : cachedResults[activeIndex] ?? '');
  const activePartialError = activeItem === 'source' || activeItem === 'image' || retrying ? null : partial?.errors[activeIndex] ?? null;
  const displayedText = activeItem === 'image' ? '' : activeItem === 'source' ? draft : activeResult;
  const activeServiceError = activeItem === 'source' || activeItem === 'image' || partial !== null || !activeItemSupported
    || (failedRequest?.reuseTargetIndex !== undefined && failedRequest.reuseTargetIndex !== activeIndex)
    || (failedRequest?.mapping !== undefined && !failedRequest.mapping.slotIndices.includes(activeIndex))
    ? null
    : serviceError;
  const displayedPartialError = localizeTranslationError(activePartialError, t);
  const displayedServiceError = localizeTranslationError(activeServiceError, t);
  const activeCanRetry = showResultsBody && !retrying && !snapshot.storageError && (
    Boolean(activePartialError)
    || Boolean(activeServiceError && !partial && failedRequest)
  );
  const activeRetryEngine = activePartialError ? undefined : failedRequest?.engine;
  const taskStatus = activeItem === 'image'
    ? null
    : displayedServiceError ?? (notice ? t(notice) : !activeItemSupported && !ocrPending && !showOcrEmpty && !showOcrFailed ? t('languageNotSupported') : null);
  const slotPending = (slotIndex: 0 | 1): boolean => {
    if (ocrPending) return true;
    if (!hasNonEmptyDraft || notice || showOcrEmpty || showOcrFailed) return false;
    if (cachedResults[slotIndex]) return false;
    const supported = slotIndex === 0 ? (sourceSupported && primarySupported) : (sourceSupported && secondarySupported);
    if (!supported) return false;
    if (debouncePending) return true;
    return (translating || retrying) && pendingSlots[slotIndex];
  };
  const primaryPending = slotPending(0);
  const secondaryPending = slotPending(1);
  const activeColumnPending = activeItem === 'primary'
    ? primaryPending
    : activeItem === 'secondary'
      ? secondaryPending
      : activeItem === 'source'
        ? ocrPending
        : false;
  const serviceMeta = translationServices[activeEngine];
  const engineItems = availableTranslationServices(capabilities.appleTranslation);

  function itemCopyInfo(item: ResultItem): { text: string; canCopy: boolean } {
    if (item === 'image') {
      const canCopy = Boolean(screenshot && native && !snapshot.storageError && capabilities.clipboardWrite);
      return { text: '', canCopy };
    }
    const index: 0 | 1 = item === 'secondary' ? 1 : 0;
    const result = item === 'source' ? '' : (notice ? '' : cachedResults[index] ?? '');
    const partialError = item === 'source' ? null : partial?.errors[index] ?? null;
    const text = item === 'source' ? draft : result;
    const columnBusy = item === 'source' ? ocrPending : slotPending(index);
    const ready = showResultsBody && !notice && !columnBusy && !showOcrEmpty && !showOcrFailed && (
      item === 'source'
        ? Boolean(draft.trim())
        : Boolean(result.trim()) && !partialError
    );
    const canCopy = ready && native && !snapshot.storageError && Boolean(text.trim()) && capabilities.clipboardWrite;
    return { text, canCopy };
  }

  const { canCopy: showCopy } = itemCopyInfo(activeItem);
  const showPaste = showCopy && capabilities.autoPaste;

  async function enlargeScreenshot(): Promise<boolean> {
    const current = screenshotRef.current;
    if (!current || !native || !capabilities.nativeChrome || enlargingScreenshotRef.current) return false;
    enlargingScreenshotRef.current = true;
    setEnlargingScreenshot(true);
    const revision = copyPasteRevision.current;
    try {
      await invoke('translation_screenshot_enlarge', { screenshotId: current.id });
      return copyPasteRevision.current === revision;
    } catch {
      return false;
    } finally {
      enlargingScreenshotRef.current = false;
      if (mounted.current) setEnlargingScreenshot(false);
    }
  }

  async function copyCurrentItem(part: ResultItem = activeItem): Promise<boolean> {
    const { canCopy, text } = itemCopyInfo(part);
    if (!canCopy || copyingParts.current.has(part)) return false;
    setPopup(null);
    setContextMenu(null);
    copyingParts.current.add(part);
    const revision = copyPasteRevision.current;
    const epoch = feedbackEpoch.current;
    try {
      if (part === 'image') {
        const current = screenshotRef.current;
        if (!current) return false;
        await invoke('translation_screenshot_copy', { screenshotId: current.id });
      } else if (part !== 'source' && (lastSlotMapping.current || standalonePending > 0 || !backendOutputSynced.current)) {
        await invoke('clipboard_text_copy', { text });
      } else {
        await invoke('translation_copy', {
          scope: 'standalone',
          part,
          ...(part === 'source' ? { sourceText: draft } : {}),
        });
      }
      if (copyPasteRevision.current !== revision) return false;
      showFeedback('copied', epoch);
      announce(t('copiedToClipboard'));
      return true;
    } catch {
      if (copyPasteRevision.current === revision) showFeedback('copyFailed', epoch);
      return false;
    } finally {
      copyingParts.current.delete(part);
    }
  }

  async function pasteCurrentItem(part: ResultItem = activeItem): Promise<boolean> {
    const { canCopy, text } = itemCopyInfo(part);
    if (!canCopy || !capabilities.autoPaste) return false;
    setPopup(null);
    setContextMenu(null);
    const revision = copyPasteRevision.current;
    try {
      const result = part === 'image'
        ? await (async () => {
          const current = screenshotRef.current;
          if (!current) return { status: 'failed' as const };
          return invoke<ClipboardResult>('translation_screenshot_paste', { screenshotId: current.id });
        })()
        : await invoke<ClipboardResult>('clipboard_text_paste', { text });
      const dispatched = copyPasteRevision.current === revision && result.status === 'dispatched';
      if (dispatched) announce(t('pastedToApp'));
      return dispatched;
    } catch {
      return false;
    }
  }

  function openRowContextMenu(item: ResultItem, x: number, y: number) {
    closePopup(true);
    userPickedItem.current = true;
    if (item !== activeItemRef.current) {
      setActiveItem(item);
    }
    setContextMenu({ item, x, y });
  }

  function buildContextMenuItems(item: ResultItem) {
    const { canCopy } = itemCopyInfo(item);
    const canPaste = canCopy && capabilities.autoPaste;
    const copyBinding = clipboardCopyBinding(capabilities.primaryModifier);
    if (item === 'image') {
      const groups: (RecordMenuItem & { action: 'paste' | 'copy' | 'enlarge' })[][] = [
        [
          {
            action: 'paste',
            label: t('translationMenuPasteImage'),
            icon: <ClipboardPaste aria-hidden="true" />,
            disabled: !canPaste,
            keyHint: canPaste ? keycapLabels({ code: 'Enter', modifiers: [] }, mac, t)[0] : undefined,
          },
          {
            action: 'copy',
            label: t('translationMenuCopyImage'),
            icon: <HistoryIcon name="doc.on.doc" />,
            disabled: !canCopy,
          },
        ],
        ...(capabilities.nativeChrome ? [[{
          action: 'enlarge' as const,
          label: t('translationScreenshotZoom'),
          icon: <Maximize2 aria-hidden="true" />,
          disabled: !screenshot || enlargingScreenshot,
          keyHint: keycapLabels({ code: 'Space', modifiers: [] }, mac, t)[0],
        }]] : []),
      ];
      return recordMenuItems(groups, mac, t, (itemAction) => (itemAction === 'copy' ? copyBinding : null));
    }
    const languageBinding: KeyBinding = { code: 'KeyO', modifiers: [capabilities.primaryModifier] };
    const labels = CONTEXT_MENU_LABEL_KEYS[item];
    const groups: (RecordMenuItem & { action: 'paste' | 'copy' | 'switchEngine' | 'switchLanguage' })[][] = [
      [
        {
          action: 'paste',
          label: t(labels.paste),
          icon: <ClipboardPaste aria-hidden="true" />,
          disabled: !canPaste,
          keyHint: canPaste ? keycapLabels({ code: 'Enter', modifiers: [] }, mac, t)[0] : undefined,
        },
        {
          action: 'copy',
          label: t(labels.copy),
          icon: <HistoryIcon name="doc.on.doc" />,
          disabled: !canCopy,
        },
      ],
      [
        {
          action: 'switchEngine',
          label: t('switchTranslationService'),
          icon: <ArrowLeftRight aria-hidden="true" />,
          keyHint: 'Tab',
        },
        {
          action: 'switchLanguage',
          label: t(labels.switchLanguage),
          icon: <Globe aria-hidden="true" />,
        },
      ],
    ];
    return recordMenuItems(groups, mac, t, (itemAction) => {
      if (itemAction === 'copy') return copyBinding;
      if (itemAction === 'switchLanguage') return languageBinding;
      return null;
    });
  }

  function focusInput(selectAll = false) {
    closePopup();
    input.current?.focus({ preventScroll: true });
    if (selectAll) input.current?.select();
  }

  function togglePin() {
    closePopup();
    void command('window_pin', { region: 'translation', pinned: !state.translationPinned });
    restoreStandaloneFocus();
  }

  function toggleShortcutsPopover() {
    if (shortcutsOpen) {
      closeShortcuts();
      restoreStandaloneFocus();
    } else {
      openShortcuts();
    }
  }

  function togglePopup(target: Popup) {
    if (popup === target) {
      overlayDismissedAt.current = Date.now();
      setPopup(null);
      restoreStandaloneFocus();
    } else {
      closeShortcuts(true);
      setContextMenu(null);
      setPopup(target);
    }
  }

  function isLanguageShortcutEvent(event: Pick<globalThis.KeyboardEvent, 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'code' | 'key'>) {
    return primaryPressed(event)
      && !event.altKey
      && !event.shiftKey
      && !(event.metaKey && event.ctrlKey)
      && (event.code === 'KeyO' || event.key.toLowerCase() === 'o');
  }

  function isClearInputShortcutEvent(event: Pick<globalThis.KeyboardEvent, 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'code' | 'key'>) {
    return primaryPressed(event)
      && !event.altKey
      && !event.shiftKey
      && !(event.metaKey && event.ctrlKey)
      && (event.code === 'Backspace' || event.code === 'Delete' || event.key === 'Backspace' || event.key === 'Delete');
  }

  function handleStandaloneKeydown(event: globalThis.KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || composing.current || event.keyCode === 229 || contextMenu) return;
    if (event.key === 'Escape' && (popup || shortcutsOpen)) {
      event.preventDefault();
      closePopup(false);
      restoreStandaloneFocus();
      return;
    }
    if (!event.metaKey && !event.ctrlKey && !event.altKey && event.key === 'Tab') {
      event.preventDefault();
      if (event.shiftKey) {
        if (shortcutsOpen) closeShortcuts();
        const activeEl = document.activeElement;
        const onInputOrRow = activeEl === input.current
          || (activeEl instanceof HTMLButtonElement && activeEl.classList.contains('translation-result-row'));
        if (!onInputOrRow || shortcutsOpen) restoreStandaloneFocus();
        return;
      }
      if (!event.repeat) togglePopup('engine');
      return;
    }
    if (isLanguageShortcutEvent(event)) {
      event.preventDefault();
      if (!event.repeat) {
        if ((showResultsBody || isScreenshotModeRef.current) && activeItemRef.current === 'image') return;
        togglePopup(canSwitchDetailLanguage ? 'detailLanguage' : 'source');
      }
      return;
    }
    if (isClearInputShortcutEvent(event)) {
      if (popup || shortcutsOpen) return;
      event.preventDefault();
      if (!event.repeat) {
        if (draftRef.current.length > 0 || isScreenshotModeRef.current) {
          clearDraft();
        } else {
          focusInput();
        }
      }
      return;
    }
    if (isClipboardCopyKey(event, capabilities.primaryModifier)) {
      if (popup || shortcutsOpen || hasActiveTextSelection(event.target)) return;
      if (showCopy) {
        event.preventDefault();
        copyKeydownHandled.current = true;
        queueMicrotask(() => { copyKeydownHandled.current = false; });
        restoreStandaloneFocus(activeItem);
        if (!event.repeat) void runAction(`copy:${activeItem}`, () => copyCurrentItem(activeItem));
      }
      return;
    }
    if (editsText(event)) return;
    if (showResultsBody && !popup && !shortcutsOpen && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
      if (event.key === 'ContextMenu' && event.target instanceof HTMLButtonElement && event.target.classList.contains('translation-result-row')) {
        const item = event.target.dataset.item as ResultItem | undefined;
        if (item && visibleResultItemsRef.current.includes(item)) {
          event.preventDefault();
          if (!event.repeat) {
            const bounds = event.target.getBoundingClientRect();
            openRowContextMenu(item, bounds.left, bounds.bottom);
          }
          return;
        }
      }
      if (event.code === 'Space' || event.key === ' ') {
        if (event.target instanceof HTMLButtonElement && !event.target.classList.contains('translation-result-row')) {
          return;
        }
        if (isScreenshotModeRef.current && activeItemRef.current === 'image') {
          event.preventDefault();
          if (!event.repeat) void enlargeScreenshot();
          return;
        }
        if (activeCanRetry) {
          event.preventDefault();
          if (!event.repeat) retryTranslation(activeRetryEngine);
          return;
        }
      }
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        cycleResultItem(event.key === 'ArrowDown' ? 1 : -1);
        return;
      }
      if ((event.key === 'Home' || event.key === 'End') && event.target instanceof HTMLButtonElement && event.target.classList.contains('translation-result-row')) {
        event.preventDefault();
        const items = visibleResultItemsRef.current;
        selectResultItem(event.key === 'Home' ? items[0] : items[items.length - 1]);
        return;
      }
    }
    const isEnterKey = event.key === 'Enter' || event.code === 'Enter' || event.code === 'NumpadEnter';
    const isPlainEnter = !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && isEnterKey;
    if ((popup || shortcutsOpen) && isEnterKey && (event.target === input.current || shortcutsOpen)) {
      event.preventDefault();
      return;
    }
    if (!popup && !shortcutsOpen && isPlainEnter) {
      if (event.target instanceof HTMLButtonElement && !event.target.classList.contains('translation-result-row')) {
        if (event.repeat) event.preventDefault();
        return;
      }
      event.preventDefault();
      if (!event.repeat && showPaste) {
        void runAction(`paste:${activeItem}`, () => pasteCurrentItem(activeItem));
      }
      return;
    }
    if (matchesBinding(shortcutBinding('focusSearch'), event)) {
      event.preventDefault();
      if (!event.repeat) focusInput(true);
    } else if (matchesBinding(shortcutBinding('pin'), event)) {
      event.preventDefault();
      if (!event.repeat) togglePin();
    } else if (matchesBinding(shortcutBinding('showShortcuts'), event)) {
      event.preventDefault();
      if (!event.repeat) toggleShortcutsPopover();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      closePopup(true);
      clearDebounce();
      void command('window_hide', { region: 'translation' });
    }
  }

  function keydown(event: KeyboardEvent) {
    if (event.defaultPrevented) return;
    handleStandaloneKeydown(event.nativeEvent);
    if (event.nativeEvent.defaultPrevented) event.preventDefault();
  }

  const standaloneKeydownRef = useRef(handleStandaloneKeydown);
  standaloneKeydownRef.current = handleStandaloneKeydown;
  const handleStandaloneCopy = useEffectEvent((event: ClipboardEvent) => {
    if (!standaloneVisible || popup || shortcutsOpen || contextMenu || event.defaultPrevented || composing.current) return;
    if (copyKeydownHandled.current) return;
    const rawTarget = event.target;
    const targetElement = eventTargetElement(rawTarget);
    const fromPage = rawTarget === document.body || rawTarget === document.documentElement || rawTarget === document || rawTarget === window;
    if (!fromPage && !(targetElement && targetElement.closest('.translation-panel'))) return;
    const fromInput = rawTarget === input.current;
    if (!fromInput && targetElement?.closest('input, textarea, [contenteditable=true]')) return;
    if (hasActiveTextSelection(rawTarget)) return;
    if (showCopy) {
      event.preventDefault();
      restoreStandaloneFocus(activeItem);
      void runAction(`copy:${activeItem}`, () => copyCurrentItem(activeItem));
    }
  });
  const handlePopupLanguageKey = useEffectEvent((event: globalThis.KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || composing.current || event.keyCode === 229) return;
    if (isLanguageShortcutEvent(event)) {
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) {
        if ((showResultsBody || isScreenshotModeRef.current) && activeItemRef.current === 'image') return;
        togglePopup(canSwitchDetailLanguage ? 'detailLanguage' : 'source');
      }
    }
  });
  useEffect(() => {
    if (!standaloneVisible) return;
    const onWindowKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const target = event.target;
      if (target instanceof Element && target.closest('.translation-panel, .floating-panel, .history-clip, .clipboard-right-panes')) return;
      standaloneKeydownRef.current(event);
    };
    const onWindowCopy = (event: ClipboardEvent) => handleStandaloneCopy(event);
    window.addEventListener('keydown', onWindowKeyDown);
    window.addEventListener('copy', onWindowCopy);
    return () => {
      window.removeEventListener('keydown', onWindowKeyDown);
      window.removeEventListener('copy', onWindowCopy);
    };
  }, [standaloneVisible]);
  useEffect(() => {
    if (!standaloneVisible || !popup) return;
    const onPopupKeyDown = (event: globalThis.KeyboardEvent) => handlePopupLanguageKey(event);
    window.addEventListener('keydown', onPopupKeyDown, true);
    return () => window.removeEventListener('keydown', onPopupKeyDown, true);
  }, [standaloneVisible, popup]);

  applyPreferences.current = (preferences) => {
    const previous = lastBroadcast.current;
    lastBroadcast.current = preferences;
    const current = { source: sourceRef.current, primary: primaryRef.current, secondary: secondaryRef.current };
    const resolveSide = (side: 'source' | 'primary' | 'secondary', incoming: string, prev: string) => {
      if (incoming === prev) return current[side];
      if (pendingLanguageInFlight.current[side] > 0 && incoming !== current[side]) return current[side];
      return incoming;
    };
    const next = {
      source: resolveSide('source', preferences.sourceLanguage, previous.sourceLanguage),
      primary: resolveSide('primary', preferences.primaryLanguage, previous.primaryLanguage),
      secondary: resolveSide('secondary', preferences.secondaryLanguage, previous.secondaryLanguage),
    };
    if (next.source === current.source && next.primary === current.primary && next.secondary === current.secondary) return;
    sourceRef.current = next.source;
    primaryRef.current = next.primary;
    secondaryRef.current = next.secondary;
    setSource(next.source);
    setPrimary(next.primary);
    setSecondary(next.secondary);
    if (!standaloneVisibleRef.current) {
      completedOutput.current = null;
      setCompletedOutputState(null);
      clearDebounce();
      cancelRequest();
      setCachedResults([]);
      setServiceError(null);
      setServiceErrorKind(null);
      setDetectedSource(null);
      return;
    }
    const text = draftRef.current;
    if (!text.trim()) return;
    clearDebounce();
    userPickedItem.current = true;
    const targets = [next.primary, next.secondary];
    const sourceChanged = next.source !== current.source;
    const primaryChanged = next.primary !== current.primary;
    const secondaryChanged = next.secondary !== current.secondary;
    if (sourceChanged || (primaryChanged && secondaryChanged)) void translateText(text, next.source, targets);
    else if (primaryChanged) void translateText(text, next.source, targets, completedOutput.current ?? undefined, 0);
    else void translateText(text, next.source, targets, completedOutput.current ?? undefined, 1);
  };

  const activeLanguageSide: TextResultItem = activeItem === 'image' ? 'source' : activeItem;
  const activePickerLabel = t(activeLanguageSide === 'source' ? 'sourceLanguage' : activeLanguageSide === 'primary' ? 'primaryLanguage' : 'secondaryLanguage');
  const activePickerTooltip = t(activeLanguageSide === 'source' ? 'switchSourceLanguage' : activeLanguageSide === 'primary' ? 'switchPrimaryLanguage' : 'switchSecondaryLanguage');
  const activePickerValue = activeLanguageSide === 'source' ? source : activeLanguageSide === 'primary' ? primary : secondary;
  const activePickerValueLabel = activeLanguageSide === 'source' ? sourceLabel : activeLanguageSide === 'primary' ? primaryLabel : secondaryLabel;
  const activePickerItems = [
    ...(activeLanguageSide === 'source' ? [autoDetectOption(t)] : []),
    ...providerLanguages(effectiveEngine, activeLanguageSide === 'source' ? 'source' : 'target', t),
  ];
  const activePickerDescription = activeLanguageSide === 'source' && source === 'auto' && detectedSource
    ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}`
    : undefined;

  const resultsPreviewVisible = standaloneVisible && showResultsBody;
  const primaryResultText = cachedResults[0] ?? '';
  const secondaryResultText = cachedResults[1] ?? '';
  const loadingRowText = t('translationLoading');
  const failedRowText = t('translationFailed');
  const slotServiceError = (slotIndex: number) => Boolean(
    serviceError
    && !cachedResults[slotIndex]
    && (failedRequest?.reuseTargetIndex === undefined || failedRequest.reuseTargetIndex === slotIndex)
    && (failedRequest?.mapping === undefined || failedRequest.mapping.slotIndices.includes(slotIndex)),
  );
  const primaryErrored = Boolean(showResultsBody && (showOcrFailed || partial?.errors[0] || slotServiceError(0) || ((!sourceSupported || !primarySupported) && hasNonEmptyDraft)));
  const secondaryErrored = Boolean(showResultsBody && (showOcrFailed || partial?.errors[1] || slotServiceError(1) || ((!sourceSupported || !secondarySupported) && hasNonEmptyDraft)));
  const primaryPreview = useMemo(
    () => resolveTargetRowPreview(showOcrEmpty, primaryErrored, primaryPending, resultsPreviewVisible && !notice, primaryResultText, failedRowText, loadingRowText),
    [showOcrEmpty, primaryErrored, primaryPending, resultsPreviewVisible, notice, primaryResultText, failedRowText, loadingRowText],
  );
  const secondaryPreview = useMemo(
    () => resolveTargetRowPreview(showOcrEmpty, secondaryErrored, secondaryPending, resultsPreviewVisible && !notice, secondaryResultText, failedRowText, loadingRowText),
    [showOcrEmpty, secondaryErrored, secondaryPending, resultsPreviewVisible, notice, secondaryResultText, failedRowText, loadingRowText],
  );
  const sourcePreview = useMemo(
    () => resolveTargetRowPreview(showOcrEmpty, showOcrFailed, false, resultsPreviewVisible, draft, failedRowText, loadingRowText),
    [showOcrEmpty, showOcrFailed, resultsPreviewVisible, draft, failedRowText, loadingRowText],
  );
  const sourceTabLabel = t('translateTabSource');
  const imageTabLabel = t('clipboardImage');
  const screenshotSummaryLabel = screenshot ? formatScreenshotSummary(screenshot) : '';
  const listRows = useMemo<{ id: ResultItem; preview: string; tag: string; errored: boolean; muted: boolean; pending: boolean }[]>(() => {
    if (!resultsPreviewVisible) return [];
    const rows: { id: ResultItem; preview: string; tag: string; errored: boolean; muted: boolean; pending: boolean }[] = [
      {
        id: 'primary',
        preview: primaryPreview,
        tag: primaryLabel,
        errored: primaryErrored,
        muted: showOcrEmpty || primaryPending,
        pending: primaryPending,
      },
      {
        id: 'secondary',
        preview: secondaryPreview,
        tag: secondaryLabel,
        errored: secondaryErrored,
        muted: showOcrEmpty || secondaryPending,
        pending: secondaryPending,
      },
      {
        id: 'source',
        preview: sourcePreview,
        tag: sourceTabLabel,
        errored: showOcrFailed,
        muted: showOcrEmpty,
        pending: false,
      },
    ];
    if (isScreenshotMode) {
      rows.push({
        id: 'image',
        preview: screenshotSummaryLabel,
        tag: imageTabLabel,
        errored: false,
        muted: false,
        pending: false,
      });
    }
    return rows;
  }, [
    resultsPreviewVisible,
    showOcrEmpty,
    primaryPreview,
    primaryLabel,
    primaryErrored,
    primaryPending,
    secondaryPreview,
    secondaryLabel,
    secondaryErrored,
    secondaryPending,
    sourcePreview,
    sourceTabLabel,
    showOcrFailed,
    isScreenshotMode,
    screenshotSummaryLabel,
    imageTabLabel,
  ]);

  const keyLabels = (binding: KeyBinding) => keycapLabels(binding, mac, t);
  const focusSearchBinding = shortcutBinding('focusSearch');
  const focusShortcutText = focusSearchBinding ? keyLabels(focusSearchBinding).join(mac ? '' : '+') : '';
  const clearShortcutText = mac ? '⌘⌫' : 'Ctrl+Backspace';
  const inputPlaceholder = focusShortcutText
    ? t('translationInputPlaceholderWithFocusAndClear').replace('{focus}', focusShortcutText).replace('{clear}', clearShortcutText)
    : t('translationInputPlaceholderWithClear').replace('{clear}', clearShortcutText);
  const showShortcutsBinding = shortcutBinding('showShortcuts');
  const shortcutsHeaderKeys = showShortcutsBinding ? keyLabels(showShortcutsBinding) : null;
  const shortcutsAriaShortcut = (() => {
    if (!showShortcutsBinding || modifierKey(showShortcutsBinding.code)) return undefined;
    const keys = keyLabels(showShortcutsBinding);
    const symbol = keys.at(-1) ?? '';
    const ariaKey = /^[!-~]$/.test(symbol) ? symbol : showShortcutsBinding.code;
    return [...showShortcutsBinding.modifiers.map((modifier) => modifier[0].toUpperCase() + modifier.slice(1)), ariaKey].join('+');
  })();

  const windowShortcutEntry = (action: ShortcutAction): ShortcutEntry[] => {
    const binding = shortcutBinding(action);
    return binding ? [{ key: action, label: t(shortcutTitles[action]), chords: [keyLabels(binding)] }] : [];
  };
  const globalEntries: ShortcutEntry[] = globalTranslationActions.flatMap((action) => {
    if (action === 'openTranslation' && !capabilities.selection) return [];
    if (action === 'screenshotTranslation' && !capabilities.screenshotTranslation) return [];
    return windowShortcutEntry(action);
  });
  const primaryModSymbol = capabilities.primaryModifier === 'meta' ? '⌘' : 'Ctrl';
  const standaloneShortcutGroups: ShortcutGroup[] = ([
    {
      id: 'quick-translate',
      title: t('quickTranslate'),
      items: [
        ...(capabilities.autoPaste && capabilities.clipboardWrite
          ? [{
            key: 'paste',
            label: t('clipboardMenuPaste'),
            chords: [keyLabels({ code: 'Enter', modifiers: [] })],
          }] : []),
        ...(capabilities.clipboardWrite
          ? [{
            key: 'copy-selection',
            label: t('copy'),
            chords: [[primaryModSymbol, 'C']],
          }] : []),
        { key: 'switch-service', label: t('switchTranslationService'), chords: [['Tab']] },
        { key: 'switch-language', label: t('switchLanguage'), chords: [[primaryModSymbol, 'O']] },
        { key: 'clear-input', label: t('clearSourceText'), chords: [[primaryModSymbol, mac ? '⌫' : 'Backspace']] },
        ...(isScreenshotMode && capabilities.nativeChrome
          ? [{ key: 'zoom-screenshot', label: t('translationScreenshotZoom'), chords: [['Space']] }]
          : []),
      ],
    },
    {
      id: 'window',
      title: t('hotkeyGroupWindowGlobal'),
      items: [
        ...globalEntries,
        { key: 'hide', label: t('hideWindow'), chords: [['Esc']] },
        ...windowShortcutEntry('focusSearch'),
        { key: 'navigate', label: t('switchItem'), chords: [['↑', '↓']] },
        ...windowShortcutEntry('pin'),
        ...windowShortcutEntry('openSettings'),
      ],
    },
  ] satisfies ShortcutGroup[]).filter((group) => group.items.length > 0);

  const shellStyle = {
    '--translation-width': `${state.translationWidth}px`,
  } as CSSProperties;

  return <div className="translation-shell" style={shellStyle}>
    <div className="translation-clip" aria-hidden={!standaloneVisible} inert={!standaloneVisible}>
      <section hidden={!standaloneVisible} className="translation-panel" data-pinned={state.translationPinned || undefined} data-tauri-drag-region="deep" aria-label={t('translation')} tabIndex={-1}
        onKeyDown={keydown}
        onKeyDownCapture={(event) => {
          if (primaryPressed(event)) {
            keydown(event);
            if (event.defaultPrevented) event.stopPropagation();
          }
        }}>
        <ClipboardFeedbackToast notice={feedback} t={t} onExpired={handleFeedbackExpired} />
        <ActivityBeam label={t('working')} active={standaloneVisible && (standalonePending > 0 || retrying || ocrPending || enlargingScreenshot)} delay={0} />
        <div className="drag-strip" data-tauri-drag-region />
        <header className="source-bar" data-detected-language={detectedSource ?? undefined} data-screenshot-mode={isScreenshotMode || undefined} data-tauri-drag-region>
          <textarea
            ref={input}
            className="source-input"
            aria-label={t('sourceLabel')}
            placeholder={inputPlaceholder}
            rows={1}
            wrap="off"
            spellCheck={false}
            data-tauri-drag-region="false"
            value={displaySource(draft)}
            onChange={(event) => {
              setContextMenu(null);
              focusResultOnReady.current = false;
              completedOutput.current = null;
              setCompletedOutputState(null);
              lastSlotMapping.current = undefined;
              cancelRequest();
              setServiceError(null);
              setServiceErrorKind(null);
              setDetectedSource(null);
              setNotice(null);
              setCachedResults([]);
              const currentShot = screenshotRef.current;
              if (currentShot && currentShot.ocrStatus !== 'ready') {
                const updatedShot: ScreenshotSession = { ...currentShot, ocrStatus: 'ready', ocrError: null };
                screenshotRef.current = updatedShot;
                setScreenshot(updatedShot);
              }
              const wasEmpty = !draftRef.current.trim() && !isScreenshotModeRef.current;
              const next = event.target.value;
              normalizedCaret.current = displaySource(next) === next ? null : displaySource(next.slice(0, event.target.selectionStart)).length;
              const edited = editSource(draft, next);
              if (!edited.trim() && !isScreenshotModeRef.current) {
                userPickedItem.current = false;
                setActiveItem('primary');
                setHasResultsSession(false);
              } else if (!wasEmpty) {
                userPickedItem.current = true;
              }
              updateDraft(edited);
              scheduleAutoTranslate(edited);
            }}
            onCompositionStart={() => {
              composing.current = true;
              if (debounceTimer.current !== null) {
                window.clearTimeout(debounceTimer.current);
                debounceTimer.current = null;
                pendingAfterComposition.current = true;
              }
            }}
            onCompositionEnd={() => {
              composing.current = false;
              if (pendingAfterComposition.current) {
                pendingAfterComposition.current = false;
                scheduleAutoTranslate(draftRef.current);
              }
            }}
            onPointerDown={beginSourceDrag}
            onPointerMove={moveSourceDrag}
            onPointerUp={(event) => stopSourceDrag(event.currentTarget, event.pointerId)}
            onPointerCancel={(event) => stopSourceDrag(event.currentTarget, event.pointerId)}
            onBlur={() => stopSourceDrag()}
          />
          {(draft.length > 0 || isScreenshotMode) && (
            <button
              type="button"
              tabIndex={-1}
              className="icon-button source-clear"
              aria-label={t('clearSourceText')}
              data-tauri-drag-region="false"
              onMouseDown={(event) => event.preventDefault()}
              onClick={clearDraft}
            >
              <X aria-hidden="true" />
            </button>
          )}
          <div className="source-bar-controls" data-tauri-drag-region="false">
            <SearchableDropdown
              value={source}
              onChange={(value) => changeLanguage('source', value)}
              label={t('sourceLanguage')}
              items={[autoDetectOption(t), ...providerLanguages(effectiveEngine, 'source', t)]}
              t={t}
              valueLabel={sourceLabel}
              description={source === 'auto' && detectedSource ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}` : undefined}
              showTooltip={false}
              side="bottom"
              open={popup === 'source'}
              onOpenChange={(open) => handlePopupOpenChange('source', open)}
              onRestoreFocus={() => restoreStandaloneFocus()}
              triggerTabIndex={-1}
              preventTriggerMouseFocus
            />
            <button
              type="button"
              tabIndex={-1}
              className="icon-button translation-pin"
              aria-label={t(state.translationPinned ? 'unpinTranslation' : 'pinTranslation')}
              aria-pressed={state.translationPinned}
              onMouseDown={(event) => event.preventDefault()}
              onClick={togglePin}
            >
              <HistoryIcon name={state.translationPinned ? 'pin.fill' : 'pin'} />
            </button>
          </div>
        </header>
        {showResultsBody ? (
          <div className="translation-body">
            <div ref={resultsList} className="translation-results-list" role="listbox" aria-label={t('translateResultsList')} data-tauri-drag-region="deep">
              {listRows.map((row) => (
                <button
                  key={row.id}
                  type="button"
                  role="option"
                  className="translation-result-row"
                  data-item={row.id}
                  data-selected={activeItem === row.id || undefined}
                  data-errored={row.errored || undefined}
                  data-muted={row.muted || undefined}
                  data-pending={row.pending || undefined}
                  aria-selected={activeItem === row.id}
                  tabIndex={activeItem === row.id ? 0 : -1}
                  data-tauri-drag-region="false"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => selectResultItem(row.id)}
                  onDoubleClick={(event) => {
                    if (
                      !event.metaKey
                      && !event.ctrlKey
                      && !event.altKey
                      && !event.shiftKey
                      && !popup
                      && !shortcutsOpen
                      && !contextMenu
                      && Date.now() - overlayDismissedAt.current >= ROW_DBLCLICK_SUPPRESS_MS
                      && capabilities.autoPaste
                      && itemCopyInfo(row.id).canCopy
                    ) {
                      void runAction(`paste:${row.id}`, () => pasteCurrentItem(row.id));
                    }
                  }}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    openRowContextMenu(row.id, event.clientX, event.clientY);
                  }}
                >
                  <span
                    className="translation-result-preview"
                    data-tooltip={row.id === 'image' ? row.preview : undefined}
                    data-tooltip-side={row.id === 'image' ? 'top' : undefined}
                    data-tooltip-overflow={row.id === 'image' ? 'true' : undefined}
                  >{row.preview}</span>
                  <span className="translation-result-lang" data-tooltip={row.tag} data-tooltip-side="top" data-tooltip-overflow="true">{row.tag}</span>
                </button>
              ))}
            </div>
            <div className="translation-detail history-panel" data-translate-view="true">
              <HistoryList
                scrollOnly
                active={standaloneVisible}
                contentKey={`${activeItem}:${activeColumnPending}:${screenshot?.id ?? ''}:${screenshot?.ocrStatus ?? ''}:${completedOutputState?.id ?? ''}:${partial?.id ?? ''}:${activePartialError ?? ''}:${taskStatus ?? ''}:${notice ?? ''}:${displayedText.length}:${draftRevision}`}
                scrollLabel={activeItem === 'image' ? t('clipboardImage') : activeItem === 'source' ? t('scrollSourceAria') : t('scrollTranslationAria')}
                list={detailList}
                pinnedList={detailPinned}
                pinned={[]}
                onNearEnd={() => {}}
              >
                <div className="clipboard-translate-result" role="region" aria-busy={activeColumnPending || undefined} aria-label={activeItem === 'image' ? t('clipboardImage') : activeItem === 'source' ? t('sourceLabel') : activeItem === 'secondary' ? t('secondaryLanguage') : t('primaryLanguage')}>
                  {activeItem === 'image' && screenshot ? (() => {
                    const screenshotImg = (
                      <img
                        src={screenshotMediaUrl(screenshot.id)}
                        width={screenshot.width}
                        height={screenshot.height}
                        decoding="async"
                        draggable={false}
                        alt={t('clipboardImage')}
                      />
                    );
                    return (
                      <div className="translation-screenshot-stage">
                        {capabilities.nativeChrome ? (
                          <button
                            type="button"
                            className="clipboard-image-trigger translation-screenshot-trigger"
                            data-tauri-drag-region="false"
                            aria-label={t('translationScreenshotZoom')}
                            onClick={() => { void enlargeScreenshot(); }}
                          >
                            {screenshotImg}
                          </button>
                        ) : (
                          <div className="translation-screenshot-frame" data-tauri-drag-region="false">
                            {screenshotImg}
                          </div>
                        )}
                      </div>
                    );
                  })() : (
                    <>
                      {displayedText && <div className="clipboard-detail-text" data-tauri-drag-region="false">{displayedText}</div>}
                      {activeColumnPending && <div className="translation-detail-loading" data-state="loading" data-tauri-drag-region="false">
                        <div className="translation-empty-content">
                          <TranslationEmptyArt />
                          <span className="translation-empty-label">{t('translationLoading')}</span>
                        </div>
                      </div>}
                      {!activeColumnPending && showOcrEmpty && <div className="translation-status" data-tauri-drag-region="false">
                        <span role="status">{t('screenshotOcrEmptyDetail')}</span>
                      </div>}
                      {!activeColumnPending && showOcrFailed && <div className="translation-status" data-tauri-drag-region="false">
                        <span role="alert">{t('screenshotOcrFailedDetail')}</span>
                      </div>}
                      {activePartialError && <div className="result-error" data-tauri-drag-region="false">
                        <span role="alert">{displayedPartialError}</span>
                        {renderRetryHint()}
                        {(languagePackAction(activePartialError) || retryElsewhere.length > 0) && (
                          <div className="translation-error-actions">
                            {languagePackAction(activePartialError)}
                            {retryElsewhere}
                          </div>
                        )}
                      </div>}
                      {activeItem !== 'source' && taskStatus && !activePartialError && <div className={activeResult ? 'translation-status with-results' : 'translation-status'} data-tauri-drag-region="false">
                        <span role={activeServiceError ? 'alert' : 'status'}>{taskStatus}</span>
                        {activeServiceError && !partial && failedRequest && renderRetryHint(failedRequest.engine)}
                        {activeServiceError && (languagePackAction(activeServiceError) || (!partial && retryElsewhere.length > 0)) && (
                          <div className="translation-error-actions">
                            {languagePackAction(activeServiceError)}{!partial && retryElsewhere}
                          </div>
                        )}
                      </div>}
                      {activeItem === 'source' && notice && <div className="translation-status with-results" data-tauri-drag-region="false">
                        <span role="status">{t(notice)}</span>
                      </div>}
                    </>
                  )}
                </div>
              </HistoryList>
            </div>
          </div>
        ) : (
          <div className="translation-empty" data-state={isWaitingTranslation ? 'loading' : 'empty'} data-tauri-drag-region>
            {!isWaitingTranslation && (serviceError || notice) ? (
              <div className="translation-status translation-empty-status" data-tauri-drag-region="false">
                <span role={serviceError ? 'alert' : 'status'}>{localizeTranslationError(serviceError, t) ?? (notice ? t(notice) : '')}</span>
                {serviceErrorKind === 'permission_required' && (
                  <div className="translation-error-actions">
                    <button type="button" onClick={() => void command('window_show', { target: 'settings', page: 'privacy' })}>
                      {t('openSettingsAction')}
                    </button>
                  </div>
                )}
              </div>
            ) : (
              <div className="translation-empty-content">
                <TranslationEmptyArt />
                <span className="translation-empty-label">{t(isWaitingTranslation ? 'translationLoading' : 'translationEmpty')}</span>
              </div>
            )}
          </div>
        )}
        <footer className="translation-footer" data-tauri-drag-region>
          <div className="translation-footer-meta" data-action="engine" data-tauri-drag-region="false">
            <SearchableDropdown
              value={activeEngine}
              onChange={(value) => selectEngine(value as Engine)}
              label={t('settingsService')}
              items={engineItems}
              t={t}
              searchable={false}
              menuWidth={216}
              triggerTitle={t('switchTranslationEngine')}
              triggerClassName="translation-footer-engine"
              iconTrigger={<>
                {serviceMeta.icon && (
                  <ServiceMark icon={serviceMeta.icon} monochrome={'monochrome' in serviceMeta} className="history-origin" />
                )}
                <span className="translation-footer-meta-text">{serviceMeta.name}</span>
                <ChevronsUpDown className="translation-footer-engine-chevron" aria-hidden="true" />
              </>}
              side="top"
              open={popup === 'engine'}
              onOpenChange={(open) => handlePopupOpenChange('engine', open)}
              onRestoreFocus={() => restoreStandaloneFocus()}
              triggerTabIndex={-1}
              preventTriggerMouseFocus
            />
          </div>
          <div className="translation-footer-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false">
            {canSwitchDetailLanguage && (
              <span className="history-action" data-action="language">
                <SearchableDropdown
                  value={activePickerValue}
                  onChange={(value) => changeLanguage(activeLanguageSide, value)}
                  label={activePickerLabel}
                  items={activePickerItems}
                  t={t}
                  valueLabel={activePickerValueLabel}
                  description={activePickerDescription}
                  triggerTitle={activePickerTooltip}
                  iconTrigger={<Globe aria-hidden="true" />}
                  side="top"
                  open={popup === 'detailLanguage'}
                  onOpenChange={(open) => handlePopupOpenChange('detailLanguage', open)}
                  onRestoreFocus={() => restoreStandaloneFocus()}
                  triggerTabIndex={-1}
                  preventTriggerMouseFocus
                />
              </span>
            )}
            <button
              ref={shortcutsButton}
              type="button"
              tabIndex={-1}
              className="icon-button history-shortcuts"
              aria-label={t('hotKey')}
              data-tooltip={shortcutsOpen ? undefined : t('hotKey')}
              data-tooltip-side="top"
              aria-expanded={shortcutsOpen}
              aria-keyshortcuts={shortcutsAriaShortcut}
              onMouseDown={(event) => event.preventDefault()}
              onClick={toggleShortcutsPopover}
            >
              <HistoryIcon name="keyboard" />
            </button>
          </div>
        </footer>
        {(shortcutsOpen || shortcutsClosing) && <ShortcutsPopover
          panelRef={shortcutsPanel}
          label={t('hotKey')}
          scrollLabel={t('scrollNamedAria').replace('{label}', t('hotKey'))}
          primaryModifier={capabilities.primaryModifier}
          headerKeys={shortcutsHeaderKeys}
          closing={shortcutsClosing}
          groups={standaloneShortcutGroups}
        />}
        {contextMenu && <RecordMenu
          x={contextMenu.x}
          y={contextMenu.y}
          items={buildContextMenuItems(contextMenu.item)}
          mac={mac}
          label={t('actions')}
          onClose={() => {
            overlayDismissedAt.current = Date.now();
            setContextMenu(null);
          }}
          onReturnFocus={(action) => {
            if (action === 'switchEngine' || action === 'switchLanguage') return;
            restoreStandaloneFocus(contextMenu.item);
          }}
          onAction={(action) => {
            const targetItem = contextMenu.item;
            overlayDismissedAt.current = Date.now();
            setContextMenu(null);
            if (action === 'paste') {
              void runAction(`paste:${targetItem}`, () => pasteCurrentItem(targetItem));
            } else if (action === 'copy') {
              void runAction(`copy:${targetItem}`, () => copyCurrentItem(targetItem));
            } else if (action === 'enlarge') {
              void enlargeScreenshot();
            } else if (action === 'switchEngine') {
              setPopup('engine');
            } else if (action === 'switchLanguage') {
              setPopup('detailLanguage');
            }
          }}
        />}
        <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
        <ActionTooltipHost />
      </section>
    </div>
  </div>;
}

function TranslationEmptyArt() {
  return <svg className="translation-empty-art" viewBox="0 0 78 60" fill="none" aria-hidden="true">
    <rect x="18" y="14" width="50" height="40" rx="6.5" fill="hsl(var(--foreground) / .08)" />
    <path d="M18.5 23.5H67.5" stroke="hsl(var(--foreground) / .09)" strokeWidth="1" />
    <circle cx="23.5" cy="18.75" r="1.45" fill="hsl(var(--foreground) / .20)" />
    <circle cx="28.5" cy="18.75" r="1.45" fill="hsl(var(--foreground) / .20)" />
    <circle cx="33.5" cy="18.75" r="1.45" fill="hsl(var(--foreground) / .20)" />
    <circle cx="25" cy="21.5" r="12.2" fill="hsl(var(--foreground) / .07)" />
    <g opacity="0.42" stroke="hsl(var(--foreground))">
      <circle cx="25" cy="21.5" r="13.2" strokeWidth="3.2" />
      <path d="M34.8 31.3L43 39.5" strokeWidth="3.4" strokeLinecap="round" />
    </g>
  </svg>;
}
