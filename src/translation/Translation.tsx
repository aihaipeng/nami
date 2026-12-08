import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { flushSync } from 'react-dom';
import { listen } from '@tauri-apps/api/event';
import { ArrowLeftRight, ChevronDown, CircleCheck, ClipboardPaste, Globe, Maximize2, X } from 'lucide-react';
import type { MessageKey } from '../shared/i18n';
import type { ViewProps } from '../App';
import { ClipboardFeedbackToast, type ClipboardFeedbackNotice } from '../clipboard/ClipboardFeedbackToast';
import type { ClipboardFeedbackKind } from '../clipboard/clipboardFeedback';
import { countUnicodeScalars } from '../clipboard/previewText';
import { ActionTooltipHost } from '../shared/ActionTooltip';
import { ActivityBeam } from '../shared/ActivityBeam';
import { createOutsideInteractionSwallower, ShortcutsPopover, type ShortcutEntry, type ShortcutGroup } from '../shared/HistoryFooter';
import { HistoryList } from '../shared/HistoryList';
import { RecordMenu, recordMenuItems, type RecordMenuItem } from '../shared/RecordMenu';
import { SearchableDropdown, ServiceMark } from '../shared/SearchableDropdown';
import { useActionDone } from '../shared/useActionDone';
import { useReducedMotion } from '../shared/useReducedMotion';
import { autoDetectOption, languageName, supportsLanguage, type TranslationEngine as Engine } from '../shared/languages';
import { appleLanguagePackMissing, availableTranslationServices, localizeTranslationError, providerLanguagesWithFallback, supportsLanguageWithFallback, translationRecoveryServices, translationServices, unsupportedLanguageReason } from '../shared/translationServices';
import {
  createTargetSlot,
  isUniformSlotEngine,
  lookupCachedTranslationVariant,
  TRANSLATION_VARIANT_CACHE_MAX_BYTES,
  TRANSLATION_VARIANT_CACHE_MAX_ENTRIES,
  TranslationVariantCache,
  type TargetSlotState,
} from '../shared/translationCache';
import { clipboardCopyBinding, eventTargetElement, hasActiveTextSelection, isClipboardCopyKey } from '../shared/clipboardShortcuts';
import { inputWithinLimits } from '../shared/input';
import { displaySource, dragSourceSelection, editSource, sourceDragDelta } from '../shared/source';
import { editsText, globalTranslationActions, keycapLabels, matchesBinding, modifierKey, shortcutTitles, type KeyBinding, type ShortcutAction } from '../shared/shortcuts';
import { translationShortcutEnabled, type ClipboardResult, type TranslationLane, type TranslationOutput, type TranslationPreferences } from '../shared/contracts';
import { HistoryIcon } from './HistoryIcon';

type Popup = 'detailLanguage' | 'engine';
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
type PartialTranslation = { id: string; translations: string[]; sourceLanguage: string; errors: (string | null)[]; targetEngines?: Engine[] };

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
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

function formatScreenshotSize(bytes?: number): string {
  if (!bytes || !Number.isFinite(bytes) || bytes <= 0) return '';
  if (bytes < 1024) return `${Math.round(bytes).toLocaleString('en')} B`;
  return bytes < 1024 * 1024
    ? `${(bytes / 1024).toLocaleString('en', { maximumFractionDigits: 1 })} KB`
    : `${(bytes / (1024 * 1024)).toLocaleString('en', { maximumFractionDigits: 1 })} MB`;
}

function formatScreenshotMeta(shot: ScreenshotSession): string {
  const parts: string[] = [];
  if (shot.width > 0 && shot.height > 0) parts.push(`${shot.width}×${shot.height}`);
  const size = formatScreenshotSize(shot.sizeBytes);
  if (size) parts.push(size);
  return parts.join(' · ');
}

function screenshotMediaUrl(id: string): string {
  const base = typeof window !== 'undefined'
    && window.location.protocol === 'http:'
    && window.location.hostname.endsWith('.localhost')
    ? 'http://nami-media.localhost'
    : 'nami-media://localhost';
  return `${base}/translation-screenshot/${encodeURIComponent(id)}`;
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
  const [sourceEngine, setSourceEngineState] = useState<Engine>(snapshot.translationEngine);
  const sourceEngineRef = useRef<Engine>(snapshot.translationEngine);
  const [sessionBaseEngine, setSessionBaseEngineState] = useState<Engine | null>(null);
  const sessionBaseEngineRef = useRef<Engine | null>(null);
  const [sourceManualLocked, setSourceManualLockedState] = useState(false);
  const sourceManualLockedRef = useRef(false);
  const [slots, setSlotsState] = useState<[TargetSlotState, TargetSlotState]>(() => [
    createTargetSlot(snapshot.translationPreferences.primaryLanguage, snapshot.translationEngine),
    createTargetSlot(snapshot.translationPreferences.secondaryLanguage, snapshot.translationEngine),
  ]);
  const slotsRef = useRef<[TargetSlotState, TargetSlotState]>(slots);
  const [retryingSlots, setRetryingSlots] = useState<[boolean, boolean]>([false, false]);
  const [debouncePending, setDebouncePending] = useState(false);
  const [notice, setNotice] = useState<'inputLimit' | null>(null);
  const [serviceError, setServiceError] = useState<string | null>(null);
  const [serviceErrorKind, setServiceErrorKind] = useState<'permission_required' | null>(null);
  const [announcement, setAnnouncement] = useState('');
  const [standalonePending, setStandalonePending] = useState(0);
  const [popup, setPopup] = useState<Popup | null>(null);
  const [contextMenu, setContextMenu] = useState<{ item: ResultItem; x: number; y: number } | null>(null);
  const [feedback, setFeedback] = useState<ClipboardFeedbackNotice | null>(null);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [shortcutsClosing, setShortcutsClosing] = useState(false);
  const [hasResultsSession, setHasResultsSession] = useState(false);
  const [screenshot, setScreenshot] = useState<ScreenshotSession | null>(null);
  const [enlargingScreenshot, setEnlargingScreenshot] = useState(false);

  const detectedSourceRef = useRef<string | null>(null);
  detectedSourceRef.current = detectedSource;
  const allEpochRef = useRef(0);
  const sessionCache = useRef(
    new TranslationVariantCache(TRANSLATION_VARIANT_CACHE_MAX_ENTRIES, TRANSLATION_VARIANT_CACHE_MAX_BYTES),
  );
  const backendOutputSynced = useRef<[boolean, boolean]>([false, false]);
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
  const activeRunReleases = useRef(new Set<() => void>());
  const laneReleases = useRef<[Set<() => void>, Set<() => void>]>([new Set(), new Set()]);
  const pendingLanguageInFlight = useRef<{ source: number; primary: number; secondary: number }>({ source: 0, primary: 0, secondary: 0 });
  const cancellation = useRef<Promise<unknown> | null>(null);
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
  const preferencesRef = useRef(snapshot.translationPreferences);
  const lastBroadcast = useRef(snapshot.translationPreferences);
  const applyPreferences = useRef<(preferences: TranslationPreferences) => void>(() => {});
  sourceRef.current = source;
  primaryRef.current = primary;
  secondaryRef.current = secondary;
  draftRef.current = draft;
  preferencesRef.current = snapshot.translationPreferences;

  function updateSourceEngine(next: Engine) {
    sourceEngineRef.current = next;
    setSourceEngineState(next);
  }

  function updateSessionBaseEngine(next: Engine | null) {
    sessionBaseEngineRef.current = next;
    setSessionBaseEngineState(next);
  }

  function updateSourceManualLocked(next: boolean) {
    sourceManualLockedRef.current = next;
    setSourceManualLockedState(next);
  }

  function updateSlots(updater: (prev: [TargetSlotState, TargetSlotState]) => [TargetSlotState, TargetSlotState]) {
    const next = updater(slotsRef.current);
    slotsRef.current = next;
    setSlotsState(next);
  }

  function updateSlot(slotIndex: 0 | 1, updater: (prev: TargetSlotState) => TargetSlotState) {
    updateSlots((prev) => (slotIndex === 0 ? [updater(prev[0]), prev[1]] : [prev[0], updater(prev[1])]));
  }

  function setSlotRetrying(slotIndex: 0 | 1, value: boolean) {
    setRetryingSlots((prev) => (prev[slotIndex] === value ? prev : slotIndex === 0 ? [value, prev[1]] : [prev[0], value]));
  }

  function updateDetectedSource(next: string | null) {
    detectedSourceRef.current = next;
    setDetectedSource(next);
  }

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
  const toolbarAction = useActionDone(actionResetKey);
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
  const primarySlot = slots[0];
  const secondarySlot = slots[1];
  const primaryAllowFallback = autoFallback && !primarySlot.manualLocked;
  const secondaryAllowFallback = autoFallback && !secondarySlot.manualLocked;
  const sourceAllowFallback = autoFallback && !sourceManualLocked;
  const primaryEngineDisplay: Engine = primarySlot.actualEngine ?? primarySlot.requestedEngine;
  const secondaryEngineDisplay: Engine = secondarySlot.actualEngine ?? secondarySlot.requestedEngine;
  const sourceSupported = supportsLanguageWithFallback(sourceEngine, 'source', source, sourceAllowFallback, capabilities.appleTranslation);
  const primarySourceSupported = supportsLanguageWithFallback(primarySlot.requestedEngine, 'source', source, primaryAllowFallback, capabilities.appleTranslation);
  const secondarySourceSupported = supportsLanguageWithFallback(secondarySlot.requestedEngine, 'source', source, secondaryAllowFallback, capabilities.appleTranslation);
  const primarySupported = supportsLanguageWithFallback(primarySlot.requestedEngine, 'target', primary, primaryAllowFallback, capabilities.appleTranslation);
  const secondarySupported = supportsLanguageWithFallback(secondarySlot.requestedEngine, 'target', secondary, secondaryAllowFallback, capabilities.appleTranslation);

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
      void translateAll(latest, sourceRef.current, [primaryRef.current, secondaryRef.current], {
        engine: snapshot.translationEngine,
        resetLocks: true,
      });
    }, AUTO_TRANSLATE_DELAY_MS);
  }

  useEffect(() => {
    ++copyPasteRevision.current;
  }, [draft, primarySlot.text, secondarySlot.text, standaloneVisible, screenshot?.id]);

  useEffect(() => {
    detailList.current?.scrollTo(0, 0);
  }, [activeItem, draft, primarySlot.text, secondarySlot.text, standaloneVisible, screenshot?.id]);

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
    clearDebounce();
    cancelRequest();
    resetSlotLocks(snapshot.translationEngine);
    setServiceError(null);
    setServiceErrorKind(null);
    updateDetectedSource(null);
    if (standaloneVisibleRef.current && draftRef.current.trim()) {
      userPickedItem.current = true;
      void translateAll(draftRef.current, sourceRef.current, [primaryRef.current, secondaryRef.current], {
        engine: snapshot.translationEngine,
        resetLocks: true,
      });
    }
  }, [snapshot.translationEngine]);

  const wasStandaloneVisible = useRef(standaloneVisible);
  useEffect(() => {
    if (wasStandaloneVisible.current && !standaloneVisible) {
      clearDebounce();
      sessionCache.current.clear();
      cancelRequest(true);
      clearAnnouncement();
      clearFeedback();
      focusResultOnReady.current = false;
      resetSlotLocks(snapshot.translationEngine);
      updateDetectedSource(null);
      backendOutputSynced.current = [false, false];
      setHasResultsSession(false);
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

  function resetSlotLocks(baseEngine: Engine) {
    updateSessionBaseEngine(null);
    updateSourceManualLocked(false);
    updateSourceEngine(baseEngine);
    updateSlots((prev) => [
      { ...createTargetSlot(primaryRef.current, baseEngine), requestRevision: prev[0].requestRevision + 1 },
      { ...createTargetSlot(secondaryRef.current, baseEngine), requestRevision: prev[1].requestRevision + 1 },
    ]);
    setRetryingSlots([false, false]);
  }

  function discardRequestView() {
    ++allEpochRef.current;
    activeRunReleases.current.forEach((release) => release());
    activeRunReleases.current.clear();
    laneReleases.current[0].forEach((release) => release());
    laneReleases.current[0].clear();
    laneReleases.current[1].forEach((release) => release());
    laneReleases.current[1].clear();
    updateSlots((prev) => [
      { ...prev[0], pending: false, requestRevision: prev[0].requestRevision + 1 },
      { ...prev[1], pending: false, requestRevision: prev[1].requestRevision + 1 },
    ]);
    setRetryingSlots([false, false]);
  }

  function enqueueBackendCancel(payload: Record<string, unknown>) {
    const prev = cancellation.current ?? Promise.resolve();
    const next = prev
      .then(() => invoke('translation_cancel', payload))
      .catch(() => {})
      .finally(() => {
        if (cancellation.current === next) cancellation.current = null;
      });
    cancellation.current = next;
  }

  function cancelRequest(clearSession = false) {
    const hasBackendWork = activeRunReleases.current.size > 0
      || laneReleases.current[0].size > 0
      || laneReleases.current[1].size > 0;
    discardRequestView();
    if (native && (hasBackendWork || clearSession)) {
      enqueueBackendCancel(clearSession ? { scope: 'standalone', clearSession: true } : { scope: 'standalone' });
    }
  }

  function cancelSlotRequest(slotIndex: 0 | 1) {
    const hasLaneWork = laneReleases.current[slotIndex].size > 0;
    laneReleases.current[slotIndex].forEach((release) => release());
    laneReleases.current[slotIndex].clear();
    updateSlot(slotIndex, (prev) => ({ ...prev, pending: false, requestRevision: prev.requestRevision + 1 }));
    setSlotRetrying(slotIndex, false);
    if (native && hasLaneWork) {
      const lane: TranslationLane = slotIndex === 0 ? 'primary' : 'secondary';
      enqueueBackendCancel({ scope: 'standalone', lane });
    }
  }

  function acquirePendingToken(slotIndex?: 0 | 1): () => void {
    let counted = true;
    const release = () => {
      if (!counted) return;
      counted = false;
      setStandalonePending((count) => Math.max(0, count - 1));
    };
    if (slotIndex === undefined) {
      activeRunReleases.current.add(release);
    } else {
      laneReleases.current[slotIndex].add(release);
    }
    setStandalonePending((count) => count + 1);
    return () => {
      if (slotIndex === undefined) {
        activeRunReleases.current.delete(release);
      } else {
        laneReleases.current[slotIndex].delete(release);
      }
      release();
    };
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

  function evaluateSlotSupport(
    engine: Engine,
    allowFallback: boolean,
    sourceLanguage: string,
    targetLanguage: string,
  ): 'source' | 'target' | null {
    return unsupportedLanguageReason(engine, allowFallback, capabilities.appleTranslation, sourceLanguage, targetLanguage);
  }

  async function translateSlot(
    slotIndex: 0 | 1,
    text: string,
    sourceLanguage: string,
    targetLanguage: string,
    engine: Engine,
    manualLocked: boolean,
    options?: { isRetry?: boolean; skipCache?: boolean; preserveDetected?: boolean },
  ) {
    const allowFallback = !manualLocked && (preferencesRef.current.autoFallback ?? true);
    setPopup(null);
    setContextMenu(null);
    setServiceError(null);
    setServiceErrorKind(null);
    setNotice(null);

    if (snapshot.storageError) {
      cancelSlotRequest(slotIndex);
      updateSlot(slotIndex, (prev) => ({
        ...prev,
        targetLanguage,
        requestedEngine: engine,
        manualLocked,
        pending: false,
      }));
      return;
    }

    if (!inputWithinLimits(text)) {
      cancelRequest();
      updateSlots((prev) => [
        { ...prev[0], text: '', actualEngine: null, pending: false, error: null, unsupportedReason: null, lastFailedEngine: null },
        { ...prev[1], text: '', actualEngine: null, pending: false, error: null, unsupportedReason: null, lastFailedEngine: null },
      ]);
      updateDetectedSource(null);
      setNotice('inputLimit');
      return;
    }

    const unsupported = evaluateSlotSupport(engine, allowFallback, sourceLanguage, targetLanguage);
    if (unsupported) {
      cancelSlotRequest(slotIndex);
      backendOutputSynced.current[slotIndex] = false;
      updateSlot(slotIndex, (prev) => ({
        ...prev,
        targetLanguage,
        requestedEngine: engine,
        actualEngine: null,
        manualLocked,
        text: '',
        pending: false,
        error: null,
        unsupportedReason: unsupported,
        lastFailedEngine: null,
      }));
      setHasResultsSession(true);
      return;
    }

    const cachedHit = options?.skipCache
      ? undefined
      : lookupCachedTranslationVariant(sessionCache.current, engine, allowFallback, capabilities.appleTranslation, sourceLanguage, targetLanguage, text);
    if (cachedHit) {
      cancelSlotRequest(slotIndex);
      backendOutputSynced.current[slotIndex] = false;
      updateSlot(slotIndex, (prev) => ({
        ...prev,
        targetLanguage,
        requestedEngine: engine,
        actualEngine: cachedHit.actualEngine,
        manualLocked,
        text: cachedHit.translatedText,
        pending: false,
        error: null,
        unsupportedReason: null,
        lastFailedEngine: null,
      }));
      if (sourceLanguage === 'auto' && !detectedSourceRef.current && cachedHit.resolvedSource && cachedHit.resolvedSource !== 'auto') {
        updateDetectedSource(cachedHit.resolvedSource);
        if (!sourceManualLockedRef.current) {
          updateSourceEngine(cachedHit.actualEngine);
        }
        maybeSmartSelectTarget(cachedHit.resolvedSource);
      }
      setHasResultsSession(true);
      return;
    }

    if (!native) {
      cancelSlotRequest(slotIndex);
      updateSlot(slotIndex, (prev) => ({
        ...prev,
        targetLanguage,
        requestedEngine: engine,
        actualEngine: null,
        manualLocked,
        text: '',
        pending: false,
        error: t('openNamiToTranslate'),
        unsupportedReason: null,
        lastFailedEngine: engine,
      }));
      setHasResultsSession(true);
      return;
    }

    const epoch = allEpochRef.current;
    const lane: TranslationLane = slotIndex === 0 ? 'primary' : 'secondary';
    const hadLaneWork = laneReleases.current[slotIndex].size > 0;
    laneReleases.current[slotIndex].forEach((release) => release());
    laneReleases.current[slotIndex].clear();
    if (hadLaneWork) {
      enqueueBackendCancel({ scope: 'standalone', lane });
    }
    const nextSlotRevision = slotsRef.current[slotIndex].requestRevision + 1;
    const releasePending = acquirePendingToken(slotIndex);
    backendOutputSynced.current[slotIndex] = false;
    updateSlot(slotIndex, (prev) => ({
      ...prev,
      targetLanguage,
      requestedEngine: engine,
      actualEngine: null,
      manualLocked,
      text: '',
      pending: true,
      error: null,
      unsupportedReason: null,
      lastFailedEngine: null,
      requestRevision: nextSlotRevision,
    }));
    if (options?.isRetry) setSlotRetrying(slotIndex, true);
    setHasResultsSession(true);

    try {
      if (cancellation.current) await cancellation.current;
      if (allEpochRef.current !== epoch || slotsRef.current[slotIndex].requestRevision !== nextSlotRevision) return;
      const result = await invoke<TranslationOutput | { partial: PartialTranslation }>('translation_run', {
        text,
        source: sourceLanguage,
        targets: [targetLanguage],
        scope: 'standalone',
        lane,
        ...(manualLocked || engine !== snapshot.translationEngine ? { retryEngine: engine } : {}),
        ...(allowFallback ? {} : { allowFallback: false }),
      });
      if (allEpochRef.current !== epoch || slotsRef.current[slotIndex].requestRevision !== nextSlotRevision) return;
      if ('partial' in result) {
        const translatedText = result.partial.translations[0] ?? '';
        const slotError = result.partial.errors[0] ?? null;
        const actualEngine = result.partial.targetEngines?.[0] ?? engine;
        if (!slotError && translatedText) {
          sessionCache.current.set(sourceLanguage, targetLanguage, text, {
            translatedText,
            actualEngine,
            resolvedSource: result.partial.sourceLanguage,
            detections: [],
          });
          updateSlot(slotIndex, (prev) => ({
            ...prev,
            actualEngine,
            text: translatedText,
            pending: false,
            error: null,
            unsupportedReason: null,
            lastFailedEngine: null,
          }));
          const resolved = result.partial.sourceLanguage === 'auto' ? null : result.partial.sourceLanguage;
          if (sourceLanguage === 'auto' && resolved && (!options?.preserveDetected || !detectedSourceRef.current)) {
            updateDetectedSource(resolved);
            if (!sourceManualLockedRef.current) updateSourceEngine(actualEngine);
            maybeSmartSelectTarget(resolved);
          }
        } else {
          updateSlot(slotIndex, (prev) => ({
            ...prev,
            actualEngine: null,
            text: '',
            pending: false,
            error: slotError ?? t('translationFailed'),
            unsupportedReason: null,
            lastFailedEngine: engine,
          }));
        }
      } else {
        const translatedText = result.translations[0] ?? '';
        const actualEngine = result.translation.targetEngines?.[0] ?? result.translation.engine ?? engine;
        if (translatedText) {
          sessionCache.current.set(sourceLanguage, targetLanguage, text, {
            translatedText,
            actualEngine,
            resolvedSource: result.sourceLanguage,
            detections: result.translation.detections,
          });
        }
        updateSlot(slotIndex, (prev) => ({
          ...prev,
          actualEngine,
          text: translatedText,
          pending: false,
          error: null,
          unsupportedReason: null,
          lastFailedEngine: null,
        }));
        const resolved = result.sourceLanguage === 'auto' ? null : result.sourceLanguage;
        if (sourceLanguage === 'auto' && resolved && (!options?.preserveDetected || !detectedSourceRef.current)) {
          updateDetectedSource(resolved);
          if (!sourceManualLockedRef.current) updateSourceEngine(actualEngine);
          maybeSmartSelectTarget(resolved);
        }
      }
    } catch (error) {
      if (allEpochRef.current === epoch && slotsRef.current[slotIndex].requestRevision === nextSlotRevision && String(error) !== 'cancelled') {
        updateSlot(slotIndex, (prev) => ({
          ...prev,
          actualEngine: null,
          text: '',
          pending: false,
          error: String(error),
          unsupportedReason: null,
          lastFailedEngine: engine,
        }));
      }
    } finally {
      if (allEpochRef.current === epoch && slotsRef.current[slotIndex].requestRevision === nextSlotRevision) {
        setSlotRetrying(slotIndex, false);
      }
      releasePending();
    }
  }

  async function translateAll(
    text: string,
    sourceLanguage: string,
    targetLanguages: [string, string],
    options: {
      engine?: Engine;
      resetLocks?: boolean;
      forceManualLock?: boolean;
    } = {},
  ) {
    cancelRequest();
    const globalAutoFallback = preferencesRef.current.autoFallback ?? true;
    const baseEngine = options.engine ?? sessionBaseEngineRef.current ?? snapshot.translationEngine;

    let slotConfigs: [{ engine: Engine; manualLocked: boolean }, { engine: Engine; manualLocked: boolean }];
    if (options.resetLocks) {
      updateSessionBaseEngine(null);
      updateSourceManualLocked(false);
      updateSourceEngine(baseEngine);
      slotConfigs = [
        { engine: baseEngine, manualLocked: false },
        { engine: baseEngine, manualLocked: false },
      ];
    } else if (options.forceManualLock) {
      updateSessionBaseEngine(baseEngine);
      updateSourceManualLocked(true);
      updateSourceEngine(baseEngine);
      slotConfigs = [
        { engine: baseEngine, manualLocked: true },
        { engine: baseEngine, manualLocked: true },
      ];
    } else {
      slotConfigs = [
        { engine: slotsRef.current[0].requestedEngine, manualLocked: slotsRef.current[0].manualLocked },
        { engine: slotsRef.current[1].requestedEngine, manualLocked: slotsRef.current[1].manualLocked },
      ];
    }

    setPopup(null);
    setContextMenu(null);
    setServiceError(null);
    setServiceErrorKind(null);
    setNotice(null);

    if (snapshot.storageError) {
      updateSlots((prev) => [
        { ...prev[0], targetLanguage: targetLanguages[0], requestedEngine: slotConfigs[0].engine, manualLocked: slotConfigs[0].manualLocked, pending: false },
        { ...prev[1], targetLanguage: targetLanguages[1], requestedEngine: slotConfigs[1].engine, manualLocked: slotConfigs[1].manualLocked, pending: false },
      ]);
      return;
    }

    if (!inputWithinLimits(text)) {
      updateSlots((prev) => [
        { ...prev[0], targetLanguage: targetLanguages[0], requestedEngine: slotConfigs[0].engine, actualEngine: null, manualLocked: slotConfigs[0].manualLocked, text: '', pending: false, error: null, unsupportedReason: null, lastFailedEngine: null },
        { ...prev[1], targetLanguage: targetLanguages[1], requestedEngine: slotConfigs[1].engine, actualEngine: null, manualLocked: slotConfigs[1].manualLocked, text: '', pending: false, error: null, unsupportedReason: null, lastFailedEngine: null },
      ]);
      updateDetectedSource(null);
      setNotice('inputLimit');
      return;
    }

    const evaluations = ([0, 1] as const).map((index) => {
      const cfg = slotConfigs[index];
      const allowFallback = !cfg.manualLocked && globalAutoFallback;
      const unsupported = evaluateSlotSupport(cfg.engine, allowFallback, sourceLanguage, targetLanguages[index]);
      const cached = unsupported
        ? undefined
        : lookupCachedTranslationVariant(sessionCache.current, cfg.engine, allowFallback, capabilities.appleTranslation, sourceLanguage, targetLanguages[index], text);
      return { index, cfg, allowFallback, unsupported, cached };
    });

    const missing = evaluations.filter((item) => !item.unsupported && !item.cached);

    // If zero slots need backend execution, apply unsupported / cached results synchronously.
    if (missing.length === 0) {
      backendOutputSynced.current = [false, false];
      updateSlots((prev) => [0, 1].map((index) => {
        const item = evaluations[index];
        return {
          ...prev[index],
          targetLanguage: targetLanguages[index],
          requestedEngine: item.cfg.engine,
          actualEngine: item.cached?.actualEngine ?? null,
          manualLocked: item.cfg.manualLocked,
          text: item.cached?.translatedText ?? '',
          pending: false,
          error: null,
          unsupportedReason: item.unsupported,
          lastFailedEngine: null,
        };
      }) as [TargetSlotState, TargetSlotState]);
      const firstHit = evaluations[0].cached ?? evaluations[1].cached;
      const resolved = sourceLanguage === 'auto' && firstHit?.resolvedSource && firstHit.resolvedSource !== 'auto'
        ? firstHit.resolvedSource
        : null;
      updateDetectedSource(resolved);
      if (firstHit && !sourceManualLockedRef.current) {
        updateSourceEngine(firstHit.actualEngine);
      }
      maybeSmartSelectTarget(resolved);
      setHasResultsSession(true);
      return;
    }

    // If both slots need backend execution with identical engine & fallback policy, run one batched `all` request.
    if (
      missing.length === 2
      && missing[0].cfg.engine === missing[1].cfg.engine
      && missing[0].allowFallback === missing[1].allowFallback
    ) {
      const batchEngine = missing[0].cfg.engine;
      const batchManualLocked = missing[0].cfg.manualLocked;
      const batchAllowFallback = missing[0].allowFallback;
      updateDetectedSource(null);
      if (!native) {
        updateSlots((prev) => [0, 1].map((index) => ({
          ...prev[index],
          targetLanguage: targetLanguages[index],
          requestedEngine: batchEngine,
          actualEngine: null,
          manualLocked: batchManualLocked,
          text: '',
          pending: false,
          error: t('openNamiToTranslate'),
          unsupportedReason: null,
          lastFailedEngine: batchEngine,
        })) as [TargetSlotState, TargetSlotState]);
        setHasResultsSession(true);
        return;
      }

      const epoch = allEpochRef.current;
      const startRevs: [number, number] = [
        slotsRef.current[0].requestRevision + 1,
        slotsRef.current[1].requestRevision + 1,
      ];
      const releasePending = acquirePendingToken();
      updateSlots((prev) => [0, 1].map((index) => ({
        ...prev[index],
        targetLanguage: targetLanguages[index],
        requestedEngine: batchEngine,
        actualEngine: null,
        manualLocked: batchManualLocked,
        text: '',
        pending: true,
        error: null,
        unsupportedReason: null,
        lastFailedEngine: null,
        requestRevision: startRevs[index],
      })) as [TargetSlotState, TargetSlotState]);

      try {
        if (cancellation.current) await cancellation.current;
        if (allEpochRef.current !== epoch) return;
        const result = await invoke<TranslationOutput | { partial: PartialTranslation }>('translation_run', {
          text,
          source: sourceLanguage,
          targets: targetLanguages,
          scope: 'standalone',
          ...(batchManualLocked || batchEngine !== snapshot.translationEngine ? { retryEngine: batchEngine } : {}),
          ...(batchAllowFallback ? {} : { allowFallback: false }),
        });
        if (allEpochRef.current !== epoch) return;
        if ('partial' in result) {
          let firstSuccessEngine: Engine | null = null;
          const slotSynced: [boolean, boolean] = [
            slotsRef.current[0].requestRevision === startRevs[0],
            slotsRef.current[1].requestRevision === startRevs[1],
          ];
          updateSlots((prev) => [0, 1].map((index) => {
            if (prev[index].requestRevision !== startRevs[index]) return prev[index];
            const translatedText = result.partial.translations[index] ?? '';
            const slotError = result.partial.errors[index] ?? null;
            const actualEngine = result.partial.targetEngines?.[index] ?? batchEngine;
            if (!slotError && translatedText) {
              if (!firstSuccessEngine) firstSuccessEngine = actualEngine;
              sessionCache.current.set(sourceLanguage, targetLanguages[index], text, {
                translatedText,
                actualEngine,
                resolvedSource: result.partial.sourceLanguage,
                detections: [],
              });
              return {
                ...prev[index],
                actualEngine,
                text: translatedText,
                pending: false,
                error: null,
                unsupportedReason: null,
                lastFailedEngine: null,
              };
            }
            return {
              ...prev[index],
              actualEngine: null,
              text: '',
              pending: false,
              error: slotError ?? t('translationFailed'),
              unsupportedReason: null,
              lastFailedEngine: batchEngine,
            };
          }) as [TargetSlotState, TargetSlotState]);
          backendOutputSynced.current = slotSynced;
          setHasResultsSession(true);
          const resolved = result.partial.sourceLanguage === 'auto' ? null : result.partial.sourceLanguage;
          updateDetectedSource(resolved);
          if (firstSuccessEngine && !sourceManualLockedRef.current) {
            updateSourceEngine(firstSuccessEngine);
          }
          maybeSmartSelectTarget(resolved);
        } else {
          const slotSynced: [boolean, boolean] = [
            slotsRef.current[0].requestRevision === startRevs[0],
            slotsRef.current[1].requestRevision === startRevs[1],
          ];
          let firstSuccessEngine: Engine | null = null;
          updateSlots((prev) => [0, 1].map((index) => {
            if (prev[index].requestRevision !== startRevs[index]) return prev[index];
            const translatedText = result.translations[index] ?? '';
            const actualEngine = result.translation.targetEngines?.[index] ?? result.translation.engine ?? batchEngine;
            if (translatedText) {
              if (!firstSuccessEngine) firstSuccessEngine = actualEngine;
              sessionCache.current.set(sourceLanguage, targetLanguages[index], text, {
                translatedText,
                actualEngine,
                resolvedSource: result.sourceLanguage,
                detections: result.translation.detections,
              });
            }
            return {
              ...prev[index],
              actualEngine,
              text: translatedText,
              pending: false,
              error: null,
              unsupportedReason: null,
              lastFailedEngine: null,
            };
          }) as [TargetSlotState, TargetSlotState]);
          backendOutputSynced.current = slotSynced;
          setHasResultsSession(true);
          const resolved = result.sourceLanguage === 'auto' ? null : result.sourceLanguage;
          updateDetectedSource(resolved);
          if (firstSuccessEngine && !sourceManualLockedRef.current) {
            updateSourceEngine(firstSuccessEngine);
          }
          maybeSmartSelectTarget(resolved);
        }
      } catch (error) {
        if (allEpochRef.current === epoch && String(error) !== 'cancelled') {
          updateSlots((prev) => [0, 1].map((index) => {
            if (prev[index].requestRevision !== startRevs[index]) return prev[index];
            return {
              ...prev[index],
              actualEngine: null,
              text: '',
              pending: false,
              error: String(error),
              unsupportedReason: null,
              lastFailedEngine: batchEngine,
            };
          }) as [TargetSlotState, TargetSlotState]);
          backendOutputSynced.current = [false, false];
          setHasResultsSession(true);
        }
      } finally {
        releasePending();
      }
      return;
    }

    // Mixed state (one cached/unsupported or slots have distinct engines/locks): run each slot independently.
    const firstHit = evaluations[0].cached ?? evaluations[1].cached;
    if (sourceLanguage === 'auto') {
      updateDetectedSource(firstHit?.resolvedSource && firstHit.resolvedSource !== 'auto' ? firstHit.resolvedSource : null);
    } else {
      updateDetectedSource(null);
    }
    await Promise.all(([0, 1] as const).map((index) => {
      const item = evaluations[index];
      return translateSlot(index, text, sourceLanguage, targetLanguages[index], item.cfg.engine, item.cfg.manualLocked);
    }));
  }

  function retrySlot(slotIndex: 0 | 1, overrideEngine?: Engine) {
    if (retryingSlots[slotIndex] || snapshot.storageError || !draftRef.current.trim()) return;
    const slot = slotsRef.current[slotIndex];
    const targetLanguage = slotIndex === 0 ? primaryRef.current : secondaryRef.current;
    focusResultOnReady.current = true;
    restoreStandaloneFocus();
    if (overrideEngine) {
      void translateSlot(slotIndex, draftRef.current, sourceRef.current, targetLanguage, overrideEngine, true, {
        isRetry: true,
        preserveDetected: true,
      });
      return;
    }
    const retryEngine = slot.lastFailedEngine ?? slot.requestedEngine;
    void translateSlot(slotIndex, draftRef.current, sourceRef.current, targetLanguage, retryEngine, slot.manualLocked, {
      isRetry: true,
      skipCache: true,
      preserveDetected: true,
    });
  }

  const activeSlotIndex: 0 | 1 = activeItem === 'secondary' ? 1 : 0;
  const activeSlot = slots[activeSlotIndex];
  const activeSlotAllowFallback = activeSlotIndex === 0 ? primaryAllowFallback : secondaryAllowFallback;
  const activeSlotRetrying = retryingSlots[activeSlotIndex];
  const activeSlotRecoveryEngine = activeSlot.lastFailedEngine ?? activeSlot.requestedEngine;
  const activeRecoveryServices = activeItem === 'primary' || activeItem === 'secondary'
    ? translationRecoveryServices({
      allowFallback: activeSlot.unsupportedReason ? false : activeSlotAllowFallback,
      appleAvailable: capabilities.appleTranslation,
      currentEngine: activeSlotRecoveryEngine,
      source,
      targets: [activeSlotIndex === 0 ? primary : secondary],
    })
    : [];

  const languagePackAction = (error: string | null | undefined, allowFallbackForSlot: boolean) => !allowFallbackForSlot && capabilities.appleTranslation && appleLanguagePackMissing(error) &&
    <button type="button" onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button>;
  const retryElsewhere = activeRecoveryServices.map(({ code, retry }) => (
    <button
      key={code}
      type="button"
      disabled={activeSlotRetrying || !!snapshot.storageError}
      onClick={() => retrySlot(activeSlotIndex, code)}
    >
      {t(retry)}
    </button>
  ));
  const renderRetryHint = (slotIndex: 0 | 1) => (
    <div className="translation-retry-hint" data-tauri-drag-region="false">
      <span>{t('translationRetryHintPrefix')}</span>
      <button
        type="button"
        className="translation-retry-button"
        disabled={retryingSlots[slotIndex] || !!snapshot.storageError}
        onClick={() => retrySlot(slotIndex)}
      >
        {t(retryingSlots[slotIndex] ? 'translationRetrying' : 'retry')}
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
    sessionCache.current.clear();
    backendOutputSynced.current = [false, false];
    setHasResultsSession(false);
    cancelRequest(true);
    normalizedCaret.current = null;
    overlayDismissedAt.current = -Infinity;
    const preferred = preferencesRef.current;
    setSource(preferred.sourceLanguage);
    updateDetectedSource(null);
    setPrimary(preferred.primaryLanguage);
    setSecondary(preferred.secondaryLanguage);
    setNotice(null);
    sourceRef.current = preferred.sourceLanguage;
    primaryRef.current = preferred.primaryLanguage;
    secondaryRef.current = preferred.secondaryLanguage;
    resetSlotLocks(snapshot.translationEngine);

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
      void translateAll(context.text, preferred.sourceLanguage, [preferred.primaryLanguage, preferred.secondaryLanguage], {
        engine: snapshot.translationEngine,
        resetLocks: true,
      });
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
      void translateAll(nextText, sourceRef.current, [primaryRef.current, secondaryRef.current], {
        engine: snapshot.translationEngine,
        resetLocks: true,
      });
      return;
    }
    cancelRequest();
    const status: ScreenshotOcrStatus = payload.status === 'failed' ? 'failed' : 'empty';
    const nextShot: ScreenshotSession = { ...current, ocrStatus: status, ocrError: payload.error ?? null };
    screenshotRef.current = nextShot;
    setScreenshot(nextShot);
    updateDraft('');
    resetSlotLocks(snapshot.translationEngine);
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
    if (side === 'source') updateDetectedSource(null);
    if (draftRef.current.trim()) {
      userPickedItem.current = true;
      focusResultOnReady.current = true;
      if (side === 'source' || swapped) {
        void translateAll(draftRef.current, next.source, [next.primary, next.secondary]);
      } else {
        const slotIndex: 0 | 1 = side === 'primary' ? 0 : 1;
        const slot = slotsRef.current[slotIndex];
        const targetLang = slotIndex === 0 ? next.primary : next.secondary;
        void translateSlot(slotIndex, draftRef.current, next.source, targetLang, slot.requestedEngine, slot.manualLocked, {
          preserveDetected: true,
        });
      }
    } else {
      cancelRequest();
      updateSlots((prev) => [
        { ...prev[0], targetLanguage: next.primary, text: '', actualEngine: null, error: null, unsupportedReason: null, lastFailedEngine: null },
        { ...prev[1], targetLanguage: next.secondary, text: '', actualEngine: null, error: null, unsupportedReason: null, lastFailedEngine: null },
      ]);
      setNotice(null);
      setServiceError(null);
      setServiceErrorKind(null);
    }
  }

  const activeEngine: Engine = activeItem === 'primary'
    ? primaryEngineDisplay
    : activeItem === 'secondary'
      ? secondaryEngineDisplay
      : sourceEngine;

  function selectEngine(nextEngine: Engine) {
    setPopup(null);
    if (activeItemRef.current === 'image') return;
    clearDebounce();
    const currentItem = activeItemRef.current;

    if (currentItem === 'source') {
      if (isUniformSlotEngine(sourceEngineRef.current, slotsRef.current, nextEngine)) return;
      if (draftRef.current.trim()) {
        userPickedItem.current = true;
        focusResultOnReady.current = true;
        void translateAll(draftRef.current, sourceRef.current, [primaryRef.current, secondaryRef.current], {
          engine: nextEngine,
          forceManualLock: true,
        });
      } else {
        updateSessionBaseEngine(nextEngine);
        updateSourceManualLocked(true);
        updateSourceEngine(nextEngine);
        updateSlots((prev) => [
          { ...prev[0], requestedEngine: nextEngine, actualEngine: null, manualLocked: true, error: null, unsupportedReason: null, lastFailedEngine: null },
          { ...prev[1], requestedEngine: nextEngine, actualEngine: null, manualLocked: true, error: null, unsupportedReason: null, lastFailedEngine: null },
        ]);
        setServiceError(null);
        setServiceErrorKind(null);
      }
      return;
    }

    const slotIndex: 0 | 1 = currentItem === 'secondary' ? 1 : 0;
    const slot = slotsRef.current[slotIndex];
    const displayedSlotEngine = slot.actualEngine ?? slot.requestedEngine;
    if (nextEngine === displayedSlotEngine && !slot.error && !slot.unsupportedReason && slot.text) {
      if (!slot.manualLocked) {
        updateSlot(slotIndex, (prev) => ({ ...prev, requestedEngine: nextEngine, manualLocked: true }));
      }
      return;
    }
    const targetLanguage = slotIndex === 0 ? primaryRef.current : secondaryRef.current;
    if (draftRef.current.trim()) {
      userPickedItem.current = true;
      focusResultOnReady.current = true;
      void translateSlot(slotIndex, draftRef.current, sourceRef.current, targetLanguage, nextEngine, true, {
        preserveDetected: true,
      });
    } else {
      updateSlot(slotIndex, (prev) => ({
        ...prev,
        requestedEngine: nextEngine,
        actualEngine: null,
        manualLocked: true,
        error: null,
        unsupportedReason: null,
        lastFailedEngine: null,
      }));
      setServiceError(null);
      setServiceErrorKind(null);
    }
  }

  function clearDraft() {
    const wasScreenshot = screenshotRef.current !== null;
    const hadSessionData = sessionCache.current.size > 0
      || Boolean(slotsRef.current[0].text || slotsRef.current[1].text);
    setContextMenu(null);
    setPopup(null);
    clearFeedback();
    focusResultOnReady.current = false;
    sessionCache.current.clear();
    backendOutputSynced.current = [false, false];
    setHasResultsSession(false);
    clearDebounce();
    cancelRequest(hadSessionData);
    resetSlotLocks(snapshot.translationEngine);
    setServiceError(null);
    setServiceErrorKind(null);
    updateDetectedSource(null);
    setNotice(null);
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
  const anyRetrying = retryingSlots[0] || retryingSlots[1];
  const isWaitingTranslation = ocrPending || anyRetrying || (hasNonEmptyDraft && (translating || debouncePending));
  const hasOutputOrPartial = Boolean(primarySlot.text || secondarySlot.text);
  const hasTargetIssueWithDraft = hasNonEmptyDraft && (
    Boolean(serviceError)
    || Boolean(primarySlot.error || secondarySlot.error)
    || Boolean(primarySlot.unsupportedReason || secondarySlot.unsupportedReason)
    || !primarySourceSupported
    || !secondarySourceSupported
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

  const canSwitchDetailLanguage = showResultsBody && activeItem !== 'image';

  useEffect(() => {
    if (!canSwitchDetailLanguage) {
      setPopup((current) => (current === 'detailLanguage' || current === 'engine' ? null : current));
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

  const activeResult = activeItem === 'source' || activeItem === 'image' ? '' : (notice ? '' : activeSlot.text);
  const displayedText = activeItem === 'image' ? '' : activeItem === 'source' ? draft : activeResult;
  const activeSlotError = activeItem === 'source' || activeItem === 'image' || activeSlotRetrying ? null : activeSlot.error;
  const activeSlotUnsupported: 'source' | 'target' | null = activeItem === 'source' || activeItem === 'image' || ocrPending || showOcrEmpty || showOcrFailed
    ? null
    : activeSlot.unsupportedReason
      ?? (activeSlotIndex === 0
        ? (!primarySourceSupported ? 'source' : !primarySupported ? 'target' : null)
        : (!secondarySourceSupported ? 'source' : !secondarySupported ? 'target' : null));
  const displayedSlotError = localizeTranslationError(activeSlotError, t);
  const activeCanRetry = showResultsBody
    && (activeItem === 'primary' || activeItem === 'secondary')
    && !activeSlotRetrying
    && !snapshot.storageError
    && Boolean(activeSlotError);
  const taskStatus = activeItem === 'image'
    ? null
    : displayedSlotError
      ?? (notice ? t(notice) : activeSlotUnsupported === 'source' ? t('sourceLanguageNotSupported') : activeSlotUnsupported === 'target' ? t('languageNotSupported') : null);
  const slotPending = (slotIndex: 0 | 1): boolean => {
    if (ocrPending) return true;
    if (!hasNonEmptyDraft || notice || showOcrEmpty || showOcrFailed) return false;
    const slot = slots[slotIndex];
    if (slot.text) return false;
    const supported = slotIndex === 0
      ? (primarySourceSupported && primarySupported && !slot.unsupportedReason)
      : (secondarySourceSupported && secondarySupported && !slot.unsupportedReason);
    if (!supported) return false;
    if (debouncePending) return true;
    return slot.pending || retryingSlots[slotIndex];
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
    const slot = slots[index];
    const result = item === 'source' ? '' : (notice ? '' : slot.text);
    const slotError = item === 'source' ? null : slot.error;
    const text = item === 'source' ? draft : result;
    const columnBusy = item === 'source' ? ocrPending : slotPending(index);
    const ready = showResultsBody && !notice && !columnBusy && !showOcrEmpty && !showOcrFailed && (
      item === 'source'
        ? Boolean(draft.trim())
        : Boolean(result.trim()) && !slotError && !slot.unsupportedReason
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

  async function copyCurrentItem(part: ResultItem = activeItem, options?: { showCopiedToast?: boolean }): Promise<boolean> {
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
      } else if (part !== 'source' && (slotsRef.current[part === 'secondary' ? 1 : 0].pending || !backendOutputSynced.current[part === 'secondary' ? 1 : 0])) {
        await invoke('clipboard_text_copy', { text });
      } else {
        await invoke('translation_copy', {
          scope: 'standalone',
          part,
          ...(part === 'source' ? { sourceText: draft } : {}),
        });
      }
      if (copyPasteRevision.current !== revision) return false;
      if (options?.showCopiedToast !== false) showFeedback('copied', epoch);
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
      if (!event.repeat && canSwitchDetailLanguage) togglePopup('engine');
      return;
    }
    if (isLanguageShortcutEvent(event)) {
      event.preventDefault();
      if (!event.repeat && canSwitchDetailLanguage) {
        togglePopup('detailLanguage');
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
          if (!event.repeat) retrySlot(activeSlotIndex);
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
      if (!event.repeat && canSwitchDetailLanguage) {
        togglePopup('detailLanguage');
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
      clearDebounce();
      cancelRequest();
      resetSlotLocks(snapshot.translationEngine);
      setServiceError(null);
      setServiceErrorKind(null);
      updateDetectedSource(null);
      return;
    }
    const text = draftRef.current;
    if (!text.trim()) return;
    clearDebounce();
    userPickedItem.current = true;
    const targets: [string, string] = [next.primary, next.secondary];
    const sourceChanged = next.source !== current.source;
    const primaryChanged = next.primary !== current.primary;
    const secondaryChanged = next.secondary !== current.secondary;
    if (sourceChanged) updateDetectedSource(null);
    if (sourceChanged || (primaryChanged && secondaryChanged)) {
      void translateAll(text, next.source, targets);
    } else if (primaryChanged) {
      const slot = slotsRef.current[0];
      void translateSlot(0, text, next.source, next.primary, slot.requestedEngine, slot.manualLocked, { preserveDetected: true });
    } else {
      const slot = slotsRef.current[1];
      void translateSlot(1, text, next.source, next.secondary, slot.requestedEngine, slot.manualLocked, { preserveDetected: true });
    }
  };

  const activeLanguageSide: TextResultItem = activeItem === 'image' ? 'source' : activeItem;
  const activePickerLabel = t(activeLanguageSide === 'source' ? 'sourceLanguage' : activeLanguageSide === 'primary' ? 'primaryLanguage' : 'secondaryLanguage');
  const activePickerTooltip = t(activeLanguageSide === 'source' ? 'switchSourceLanguage' : activeLanguageSide === 'primary' ? 'switchPrimaryLanguage' : 'switchSecondaryLanguage');
  const activePickerValue = activeLanguageSide === 'source' ? source : activeLanguageSide === 'primary' ? primary : secondary;
  const activePickerValueLabel = activeLanguageSide === 'source' ? sourceLabel : activeLanguageSide === 'primary' ? primaryLabel : secondaryLabel;
  const activePickerDisplayLabel = activeLanguageSide === 'source' && source === 'auto' && detectedSource
    ? `${t('autoDetect')} · ${languageName(detectedSource, t)}`
    : activePickerValueLabel;
  const activePickerEngine: Engine = activeLanguageSide === 'source'
    ? sourceEngine
    : activeLanguageSide === 'primary'
      ? primaryEngineDisplay
      : secondaryEngineDisplay;
  const activePickerAllowFallback = activeLanguageSide === 'source'
    ? sourceAllowFallback
    : activeLanguageSide === 'primary'
      ? primaryAllowFallback
      : secondaryAllowFallback;
  const activePickerItems = [
    ...(activeLanguageSide === 'source' ? [autoDetectOption(t)] : []),
    ...providerLanguagesWithFallback(
      activePickerEngine,
      activeLanguageSide === 'source' ? 'source' : 'target',
      activePickerAllowFallback,
      capabilities.appleTranslation,
      t,
    ),
  ];
  const activePickerDescription = activeLanguageSide === 'source' && source === 'auto' && detectedSource
    ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}`
    : undefined;
  const activeCopyLabel = t(
    activeItem === 'image'
      ? 'translationMenuCopyImage'
      : activeItem === 'source'
        ? 'copyTranslateSource'
        : activeItem === 'secondary'
          ? 'copyTranslateSecondary'
          : 'copyTranslatePrimary',
  );
  const activePasteLabel = t(
    activeItem === 'image'
      ? 'translationMenuPasteImage'
      : activeItem === 'source'
        ? 'pasteTranslateSource'
        : activeItem === 'secondary'
          ? 'pasteTranslateSecondary'
          : 'pasteTranslatePrimary',
  );
  const characterCount = useMemo(
    () => (activeItem === 'image' ? 0 : countUnicodeScalars(displayedText)),
    [activeItem, displayedText],
  );
  const detailFooterMeta = useMemo(() => {
    if (activeItem === 'image') return screenshot ? formatScreenshotMeta(screenshot) : '';
    if (activeColumnPending || showOcrEmpty || showOcrFailed || taskStatus || !displayedText) return '';
    return characterCount === 1
      ? t('translationCharacterCountOne')
      : t('translationCharacterCountMany').replace('{count}', characterCount.toLocaleString('en'));
  }, [activeItem, screenshot, activeColumnPending, showOcrEmpty, showOcrFailed, taskStatus, displayedText, characterCount, t]);

  const resultsPreviewVisible = standaloneVisible && showResultsBody;
  const primaryResultText = primarySlot.text;
  const secondaryResultText = secondarySlot.text;
  const loadingRowText = t('translationLoading');
  const failedRowText = t('translationFailed');
  const primaryErrored = Boolean(showResultsBody && (
    showOcrFailed
    || primarySlot.error
    || primarySlot.unsupportedReason
    || ((!primarySourceSupported || !primarySupported) && hasNonEmptyDraft)
  ));
  const secondaryErrored = Boolean(showResultsBody && (
    showOcrFailed
    || secondarySlot.error
    || secondarySlot.unsupportedReason
    || ((!secondarySourceSupported || !secondarySupported) && hasNonEmptyDraft)
  ));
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
  const primaryRowTag = t('translateTabPrimary');
  const secondaryRowTag = t('translateTabSecondary');
  const sourceRowTag = t('translationRowSource');
  const imageRowTag = t('clipboardImage');
  const screenshotTimeLabel = screenshot ? formatScreenshotTime(screenshot.capturedAtMs) : '';
  const listRows = useMemo<{ id: ResultItem; preview: string; tag: string; errored: boolean; muted: boolean; pending: boolean }[]>(() => {
    if (!resultsPreviewVisible) return [];
    const rows: { id: ResultItem; preview: string; tag: string; errored: boolean; muted: boolean; pending: boolean }[] = [
      {
        id: 'primary',
        preview: primaryPreview,
        tag: primaryRowTag,
        errored: primaryErrored,
        muted: showOcrEmpty || primaryPending,
        pending: primaryPending,
      },
      {
        id: 'secondary',
        preview: secondaryPreview,
        tag: secondaryRowTag,
        errored: secondaryErrored,
        muted: showOcrEmpty || secondaryPending,
        pending: secondaryPending,
      },
      {
        id: 'source',
        preview: sourcePreview,
        tag: sourceRowTag,
        errored: showOcrFailed,
        muted: showOcrEmpty,
        pending: false,
      },
    ];
    if (isScreenshotMode) {
      rows.push({
        id: 'image',
        preview: screenshotTimeLabel,
        tag: imageRowTag,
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
    primaryRowTag,
    primaryErrored,
    primaryPending,
    secondaryPreview,
    secondaryRowTag,
    secondaryErrored,
    secondaryPending,
    sourcePreview,
    sourceRowTag,
    showOcrFailed,
    isScreenshotMode,
    screenshotTimeLabel,
    imageRowTag,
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

  const shortcutsTriggerButton = (
    <button
      ref={shortcutsButton}
      type="button"
      tabIndex={-1}
      className="icon-button history-shortcuts"
      aria-label={t('hotKey')}
      aria-expanded={shortcutsOpen}
      aria-keyshortcuts={shortcutsAriaShortcut}
      onMouseDown={(event) => event.preventDefault()}
      onClick={toggleShortcutsPopover}
    >
      <HistoryIcon name="keyboard" />
    </button>
  );

  const shellStyle = {
    '--translation-width': `${state.translationWidth}px`,
    '--translation-list-width': `${state.translationListWidth ?? 300}px`,
    '--translation-detail-width': `${state.translationDetailWidth ?? 520}px`,
  } as CSSProperties;

  return <div className="translation-shell" data-resize-pane={state.translationResizePane ?? 'detail'} style={shellStyle}>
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
        <ActivityBeam label={t('working')} active={standaloneVisible && (standalonePending > 0 || anyRetrying || ocrPending || enlargingScreenshot)} delay={0} />
        <div className="drag-strip" data-tauri-drag-region />
        <header className="source-bar" data-detected-language={detectedSource ?? undefined} data-screenshot-mode={isScreenshotMode || undefined} data-tauri-drag-region>
          <div className="source-input-wrap" data-tauri-drag-region="false">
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
                cancelRequest();
                resetSlotLocks(snapshot.translationEngine);
                setServiceError(null);
                setServiceErrorKind(null);
                updateDetectedSource(null);
                setNotice(null);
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
            <span className="source-input-placeholder" aria-hidden="true">{inputPlaceholder}</span>
          </div>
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
            <aside className="translation-sidebar" data-tauri-drag-region="deep">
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
              <div className="translation-language-summary" aria-label={t('settingsLanguages')} data-tauri-drag-region="deep">
                <div className="translation-language-summary-row" data-side="source">
                  <span className="translation-language-summary-label">{t('translateMetaSource')}</span>
                  <span className="translation-language-summary-pills">
                    {source === 'auto' ? (
                      <>
                        <span className="translation-language-pill" data-tone="auto">{t('autoDetect')}</span>
                        {detectedSource && (
                          <span
                            className="translation-language-pill"
                            data-tone="detected"
                            data-tooltip={languageName(detectedSource, t)}
                            data-tooltip-side="top"
                            data-tooltip-overflow="true"
                          >{languageName(detectedSource, t)}</span>
                        )}
                      </>
                    ) : (
                      <span
                        className="translation-language-pill"
                        data-tone="detected"
                        data-unavailable={!sourceSupported || undefined}
                        data-tooltip={sourceLabel}
                        data-tooltip-side="top"
                        data-tooltip-overflow="true"
                      >{sourceLabel}</span>
                    )}
                  </span>
                </div>
                <div className="translation-language-summary-row" data-side="primary">
                  <span className="translation-language-summary-label">{t('translateTabPrimary')}</span>
                  <span className="translation-language-summary-pills">
                    <span
                      className="translation-language-pill"
                      data-tone="primary"
                      data-unavailable={!primarySupported || undefined}
                      data-tooltip={primaryLabel}
                      data-tooltip-side="top"
                      data-tooltip-overflow="true"
                    >{primaryLabel}</span>
                  </span>
                </div>
                <div className="translation-language-summary-row" data-side="secondary">
                  <span className="translation-language-summary-label">{t('translateTabSecondary')}</span>
                  <span className="translation-language-summary-pills">
                    <span
                      className="translation-language-pill"
                      data-tone="secondary"
                      data-unavailable={!secondarySupported || undefined}
                      data-tooltip={secondaryLabel}
                      data-tooltip-side="top"
                      data-tooltip-overflow="true"
                    >{secondaryLabel}</span>
                  </span>
                </div>
              </div>
            </aside>
            <div className="translation-detail history-panel" data-translate-view="true">
              <header className="translation-detail-toolbar" data-tauri-drag-region>
                <div className="translation-detail-toolbar-left" data-tauri-drag-region="false">
                  {activeItem !== 'image' && (
                    <>
                      <span className="translation-detail-control" data-action="engine">
                        <SearchableDropdown
                          value={activeEngine}
                          onChange={(value) => selectEngine(value as Engine)}
                          label={t('settingsService')}
                          items={engineItems}
                          t={t}
                          searchable={false}
                          menuWidth={216}
                          triggerTitle={t('switchTranslationEngine')}
                          triggerClassName="translation-detail-select"
                          showTooltip={false}
                          iconTrigger={<>
                            {serviceMeta.icon && (
                              <ServiceMark icon={serviceMeta.icon} monochrome={'monochrome' in serviceMeta} className="history-origin" />
                            )}
                            <span className="translation-detail-select-text">{serviceMeta.name}</span>
                            <ChevronDown className="translation-detail-select-chevron" aria-hidden="true" />
                          </>}
                          side="bottom"
                          align="start"
                          open={popup === 'engine'}
                          onOpenChange={(open) => handlePopupOpenChange('engine', open)}
                          onRestoreFocus={() => restoreStandaloneFocus()}
                          triggerTabIndex={-1}
                          preventTriggerMouseFocus
                        />
                      </span>
                      <span className="translation-detail-control" data-action="language">
                        <SearchableDropdown
                          value={activePickerValue}
                          onChange={(value) => changeLanguage(activeLanguageSide, value)}
                          label={activePickerLabel}
                          items={activePickerItems}
                          t={t}
                          valueLabel={activePickerDisplayLabel}
                          description={activePickerDescription}
                          triggerTitle={activePickerTooltip}
                          triggerClassName="translation-detail-select"
                          showTooltip={false}
                          iconTrigger={<>
                            <Globe className="translation-detail-select-icon" aria-hidden="true" />
                            <span className="translation-detail-select-text">{activePickerDisplayLabel}</span>
                            <ChevronDown className="translation-detail-select-chevron" aria-hidden="true" />
                          </>}
                          side="bottom"
                          align="start"
                          open={popup === 'detailLanguage'}
                          onOpenChange={(open) => handlePopupOpenChange('detailLanguage', open)}
                          onRestoreFocus={() => restoreStandaloneFocus()}
                          triggerTabIndex={-1}
                          preventTriggerMouseFocus
                        />
                      </span>
                    </>
                  )}
                </div>
                <div className="translation-detail-toolbar-right" role="group" aria-label={t('actions')} data-tauri-drag-region="false">
                  {activeItem === 'image' && capabilities.nativeChrome && (
                    <button
                      type="button"
                      tabIndex={-1}
                      data-action="zoom"
                      className="icon-button"
                      aria-label={t('translationScreenshotZoom')}
                      disabled={!screenshot || enlargingScreenshot}
                      onMouseDown={(event) => event.preventDefault()}
                      onClick={() => { void enlargeScreenshot(); }}
                    >
                      <Maximize2 aria-hidden="true" />
                    </button>
                  )}
                  <button
                    type="button"
                    tabIndex={-1}
                    data-action="copy"
                    className={toolbarAction.doneKey === 'copy' ? 'icon-button record-copied' : 'icon-button'}
                    aria-label={activeCopyLabel}
                    disabled={!showCopy}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => {
                      void toolbarAction.run('copy', () => copyCurrentItem(activeItem, { showCopiedToast: false }), { lockWhileDone: true });
                    }}
                  >
                    {toolbarAction.doneKey === 'copy' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <HistoryIcon name="doc.on.doc" />}
                  </button>
                  {capabilities.autoPaste && (
                    <button
                      type="button"
                      tabIndex={-1}
                      data-action="paste"
                      className={toolbarAction.doneKey === 'paste' ? 'icon-button record-copied' : 'icon-button'}
                      aria-label={activePasteLabel}
                      disabled={!showPaste}
                      onMouseDown={(event) => event.preventDefault()}
                      onClick={() => {
                        void toolbarAction.run('paste', () => pasteCurrentItem(activeItem), { lockWhileDone: true });
                      }}
                    >
                      {toolbarAction.doneKey === 'paste' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <ClipboardPaste aria-hidden="true" />}
                    </button>
                  )}
                </div>
              </header>
              <HistoryList
                scrollOnly
                active={standaloneVisible}
                contentKey={`${activeItem}:${activeColumnPending}:${screenshot?.id ?? ''}:${screenshot?.ocrStatus ?? ''}:${activeEngine}:${activeSlotError ?? ''}:${activeSlotUnsupported ?? ''}:${taskStatus ?? ''}:${notice ?? ''}:${displayedText.length}:${draftRevision}`}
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
                      {activeItem !== 'source' && activeSlotError && <div className="result-error" data-tauri-drag-region="false">
                        <span role="alert">{displayedSlotError}</span>
                        {renderRetryHint(activeSlotIndex)}
                        {(languagePackAction(activeSlotError, activeSlotAllowFallback) || retryElsewhere.length > 0) && (
                          <div className="translation-error-actions">
                            {languagePackAction(activeSlotError, activeSlotAllowFallback)}
                            {retryElsewhere}
                          </div>
                        )}
                      </div>}
                      {activeItem !== 'source' && taskStatus && !activeSlotError && <div className={activeResult ? 'translation-status with-results' : 'translation-status'} data-tauri-drag-region="false">
                        <span role="status">{taskStatus}</span>
                        {(activeSlotUnsupported === 'source' || retryElsewhere.length > 0) && (
                          <div className="translation-error-actions">
                            {activeSlotUnsupported === 'source' && (
                              <button type="button" onClick={() => changeLanguage('source', 'auto')}>
                                {t('switchSourceToAuto')}
                              </button>
                            )}
                            {retryElsewhere}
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
              <footer className="translation-detail-footer" data-tauri-drag-region>
                <span className="translation-detail-meta" data-meta={activeItem === 'image' ? 'image' : 'characters'}>
                  {detailFooterMeta}
                </span>
                <div className="translation-footer-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false">
                  {shortcutsTriggerButton}
                </div>
              </footer>
            </div>
          </div>
        ) : (
          <>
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
            <footer className="translation-footer" data-tauri-drag-region>
              <div className="translation-footer-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false">
                {shortcutsTriggerButton}
              </div>
            </footer>
          </>
        )}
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
