import { lazy, Suspense, useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { flushSync } from 'react-dom';
import { listen } from '@tauri-apps/api/event';
import { ArrowLeftRight, ChevronsUpDown, ClipboardPaste, Globe, X } from 'lucide-react';
import type { MessageKey } from '../shared/i18n';
import type { ViewProps } from '../App';
import { ClipboardFeedbackToast, type ClipboardFeedbackNotice } from '../clipboard/ClipboardFeedbackToast';
import type { ClipboardFeedbackKind } from '../clipboard/clipboardFeedback';
import { RecordsWorkspace as LazyRecordsWorkspace } from '../shared/lazyView';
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
import { cn } from '../lib/utils';
import { useClipboardRightKeyBridge } from '../shared/clipboardRightKeys';
import { useRecordsPreviewShortcut } from '../shared/recordPreviewShortcut';
import { HistoryDivider } from './HistoryDivider';
import { HistoryIcon } from './HistoryIcon';

const LazyClipboardDetail = lazy(() => import('../clipboard/ClipboardDetail').then((module) => ({ default: module.ClipboardDetail })));

type Popup = 'source' | 'detailLanguage' | 'engine';
type ResultItem = 'primary' | 'secondary' | 'source';
type TranslationRequest = { text: string; source: string; targets: string[] };
type TargetMapping = { totalTargets: number; targetLanguages: string[]; slotIndices: number[] };
type PartialTranslation = { id: string; translations: string[]; sourceLanguage: string; errors: (string | null)[] };

const RESULT_ITEMS: readonly ResultItem[] = ['primary', 'secondary', 'source'];
const CONTEXT_MENU_LABEL_KEYS: Record<ResultItem, { paste: MessageKey; copy: MessageKey; switchLanguage: MessageKey }> = {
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

function previewSingleLine(text: string): string {
  return text.replace(/[\r\n\t]+/g, ' ').replace(/\s{2,}/g, ' ').trim();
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

  const requestRevision = useRef(0);
  const copyPasteRevision = useRef(0);
  const copyKeydownHandled = useRef(false);
  const feedbackSeq = useRef(0);
  const feedbackEpoch = useRef(0);
  const mounted = useRef(true);
  const focusResultOnReady = useRef(false);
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
  const receiveSelection = useRef<(context: { text: string; error: string | null }) => void>(() => {});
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
  const clipboardRightVisible = state.clipboardVisible && state.clipboardDetailVisible;
  const [detailEverOpened, setDetailEverOpened] = useState(() => clipboardRightVisible);
  const [cacheClearEpoch, setCacheClearEpoch] = useState(0);
  if (clipboardRightVisible && !detailEverOpened) {
    setDetailEverOpened(true);
  }
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const subscription = listen('clipboard_cache_cleared', () => {
      if (!disposed) setCacheClearEpoch((value) => value + 1);
    });
    return () => {
      disposed = true;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native]);
  const rightVisible = standaloneVisible || clipboardRightVisible;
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

  const actionResetKey = `${standaloneVisible}:${activeItem}:${draftRevision}`;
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

  useRecordsPreviewShortcut({
    active: clipboardRightVisible,
    blocked: state.recordsEditorOpen,
    includedContainer: snapshot.capabilities.nativeHistory ? undefined : '.clipboard-right-panes',
    excludedContainers: '.translation-panel, .preview-bar',
    snapshot,
    native,
    onPreview: () => {
      void command('records_details_toggle', { returnFocus: true });
    },
  });
  useClipboardRightKeyBridge({
    active: clipboardRightVisible,
    snapshot,
    native,
  });

  const committedClipboardWidth = useRef(state.clipboardWidth);
  const clipboardWidthChanged = committedClipboardWidth.current !== state.clipboardWidth;
  useLayoutEffect(() => { committedClipboardWidth.current = state.clipboardWidth; }, [state.clipboardWidth]);

  const autoFallback = snapshot.translationPreferences.autoFallback ?? true;
  const effectiveEngine: Engine = sessionEngine ?? snapshot.translationEngine;
  const sourceSupported = supportsLanguageWithFallback(effectiveEngine, 'source', source, autoFallback, capabilities.appleTranslation);
  const primarySupported = supportsLanguageWithFallback(effectiveEngine, 'target', primary, autoFallback, capabilities.appleTranslation);
  const secondarySupported = supportsLanguageWithFallback(effectiveEngine, 'target', secondary, autoFallback, capabilities.appleTranslation);
  const activeItemSupported = activeItem === 'source'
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
  }, [draft, cachedResults, partial?.id, standaloneVisible]);

  useEffect(() => {
    detailList.current?.scrollTo(0, 0);
  }, [activeItem, draft, cachedResults, partial?.id, standaloneVisible]);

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
      const context = await invoke<{ text: string; error: string | null; presentationId?: number } | null>('selection_take');
      if (disposed || !context) return;
      if (context.presentationId !== undefined) {
        if (context.presentationId <= latestPresentation) return;
        latestPresentation = context.presentationId;
      }
      flushSync(() => receiveSelection.current(context));
      if (context.presentationId !== undefined) await invoke('selection_present', { presentationId: context.presentationId });
    };
    const remove = listen('selection_ready', () => { void take().catch(() => setServiceError(t('selectionReadError'))); });
    if (capabilities.selection) {
      void remove.then(take).catch(() => { if (!disposed) setServiceError(t('selectionReadError')); });
    }
    return () => { disposed = true; void remove.then((unlisten) => unlisten()); };
  }, [native, capabilities.selection]);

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
      userPickedItem.current = false;
      overlayDismissedAt.current = -Infinity;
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
  }

  function cancelRequest() {
    const hasBackendWork = activeRunReleases.current.size > 0 || partialTicket.current !== null;
    discardRequestView();
    if (native && hasBackendWork) {
      cancellation.current = cancellation.current.then(() => invoke('translation_cancel', { scope: 'standalone' })).catch(() => {});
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
    const preservesDetection = refreshTarget !== undefined && reuse?.text === text && reuse.translation.requestedSource === sourceLanguage;
    const retained = targetLanguages.map((target, index) => index !== refreshTarget && reuse?.text === text
      && reuse.translation.requestedSource === sourceLanguage
      && (reuse.translation.targetEngines?.[index] ?? reuse.translation.engine) === targetEngine
      && reuse.translation.strategyVersion === TRANSLATION_STRATEGY_VERSION
      && reuse.targetLanguages[index] === target ? reuse.translations[index] ?? '' : '');
    setPopup(null);
    setContextMenu(null);
    setCachedResults(retained);
    if (!retained.some(Boolean)) {
      completedOutput.current = null;
      setCompletedOutputState(null);
    }
    setServiceError(null);
    setServiceErrorKind(null);
    setNotice(null);
    if (!preservesDetection) setDetectedSource(null);
    if (snapshot.storageError) return;
    const fallbackEnabled = preferencesRef.current.autoFallback ?? true;
    if (!supportsLanguageWithFallback(targetEngine, 'source', sourceLanguage, fallbackEnabled, capabilities.appleTranslation)) return;
    const supportedIndices = targetLanguages.reduce<number[]>((indices, target, index) => {
      if (supportsLanguageWithFallback(targetEngine, 'target', target, fallbackEnabled, capabilities.appleTranslation)) indices.push(index);
      return indices;
    }, []);
    if (supportedIndices.length === 0) return;
    if (!inputWithinLimits(text)) { setNotice('inputLimit'); return; }
    if (!native) { setServiceError(t('openNamiToTranslate')); setServiceErrorKind(null); return; }
    const revision = requestRevision.current;
    let counted = true;
    const releasePending = () => {
      if (!counted) return;
      counted = false;
      setStandalonePending((count) => Math.max(0, count - 1));
    };
    activeRunReleases.current.add(releasePending);
    setStandalonePending((count) => count + 1);
    await cancellation.current;
    if (requestRevision.current !== revision) {
      activeRunReleases.current.delete(releasePending);
      releasePending();
      return;
    }
    const fullTargets = supportedIndices.length === targetLanguages.length;
    const mapping = fullTargets ? undefined : { totalTargets: targetLanguages.length, targetLanguages, slotIndices: supportedIndices };
    lastSlotMapping.current = mapping;
    await runTranslation(
      { text, source: sourceLanguage, targets: supportedIndices.map((index) => targetLanguages[index]) },
      revision,
      {
        ...(fullTargets && refreshTarget !== undefined && reuse?.text === text ? { reuseTargetIndex: refreshTarget } : {}),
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
        completedOutput.current = null;
        setCompletedOutputState(null);
        partialTicket.current = { id: result.partial.id, request, pending: false, mapping };
        setPartial(expanded);
        setPartialEngine(engine);
        setCachedResults(expanded.translations);
        const resolved = expanded.sourceLanguage === 'auto' ? null : expanded.sourceLanguage;
        setDetectedSource(resolved);
        maybeSmartSelectTarget(resolved);
      } else {
        const expanded = expandOutput(result, mapping);
        completedOutput.current = expanded;
        setCompletedOutputState(expanded);
        partialTicket.current = null;
        setPartial(null);
        setCachedResults(expanded.translations);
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
        }
      }
    } finally {
      if ((options.retryId || options.retryEngine) && requestRevision.current === revision) {
        if (partialTicket.current) partialTicket.current.pending = false;
        setRetrying(false);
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
  const showCurrentRetry = autoFallback || retryServices.length === 0;
  const retryCurrent = !partial && failedRequest && showCurrentRetry &&
    <button type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation(failedRequest.engine)}>{t(retrying ? 'translationRetrying' : 'retry')}</button>;
  const retryElsewhere = retryServices.map(({ code, retry }) => <button key={code} type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation(code)}>
    {t(retry)}
  </button>);

  receiveSelection.current = (context) => {
    setPopup(null);
    setContextMenu(null);
    clearDebounce();
    clearFeedback();
    completedOutput.current = null;
    setCompletedOutputState(null);
    lastSlotMapping.current = undefined;
    cancelRequest();
    normalizedCaret.current = null;
    userPickedItem.current = false;
    overlayDismissedAt.current = -Infinity;
    focusResultOnReady.current = Boolean(context.text.trim());
    setActiveItem('primary');
    setSessionEngine(null);
    sessionEngineRef.current = null;
    const preferred = preferencesRef.current;
    updateDraft(context.text);
    setSource(preferred.sourceLanguage);
    setDetectedSource(null);
    setPrimary(preferred.primaryLanguage);
    setSecondary(preferred.secondaryLanguage);
    setCachedResults([]);
    setNotice(null);
    sourceRef.current = preferred.sourceLanguage;
    primaryRef.current = preferred.primaryLanguage;
    secondaryRef.current = preferred.secondaryLanguage;
    setServiceError(context.error === 'permission_required' ? t('selectionPermissionRequired') : context.error === 'selection_copy_no_change' ? t('selectionCopyDisabled') : context.error ? t('selectionUnavailable') : null);
    setServiceErrorKind(context.error === 'permission_required' ? 'permission_required' : null);
    if (context.text.trim()) {
      void translateText(context.text, preferred.sourceLanguage, [preferred.primaryLanguage, preferred.secondaryLanguage], undefined, undefined, snapshot.translationEngine);
    }
    input.current?.focus({ preventScroll: true });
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
  const activeEngine: Engine = (activeItem !== 'source'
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
    completedOutput.current = null;
    setCompletedOutputState(null);
    if (nextSource !== sourceRef.current) {
      sourceRef.current = nextSource;
      setSource(nextSource);
    }
    if (draftRef.current.trim()) {
      focusResultOnReady.current = true;
      void translateText(draftRef.current, nextSource, [primaryRef.current, secondaryRef.current], undefined, undefined, nextEngine);
    } else {
      setServiceError(null);
      setServiceErrorKind(null);
    }
  }

  function clearDraft() {
    setContextMenu(null);
    clearFeedback();
    focusResultOnReady.current = false;
    completedOutput.current = null;
    setCompletedOutputState(null);
    lastSlotMapping.current = undefined;
    clearDebounce();
    cancelRequest();
    setServiceError(null);
    setServiceErrorKind(null);
    setDetectedSource(null);
    setNotice(null);
    setCachedResults([]);
    userPickedItem.current = false;
    overlayDismissedAt.current = -Infinity;
    setActiveItem('primary');
    updateDraft('');
    input.current?.focus({ preventScroll: true });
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
    const index = RESULT_ITEMS.indexOf(activeItemRef.current);
    const next = RESULT_ITEMS[(index + delta + RESULT_ITEMS.length) % RESULT_ITEMS.length];
    selectResultItem(next);
  }

  const hasNonEmptyDraft = Boolean(draft.trim());
  const hasOutputOrPartial = partial !== null || cachedResults.some((item) => Boolean(item));
  const hasTargetIssueWithDraft = hasNonEmptyDraft && (
    Boolean(serviceError)
    || !sourceSupported
    || !primarySupported
    || !secondarySupported
  );
  const showResultsBody = hasNonEmptyDraft && (hasOutputOrPartial || hasTargetIssueWithDraft);
  const translating = standalonePending > 0;
  const isWaitingTranslation = hasNonEmptyDraft && (translating || debouncePending);

  useEffect(() => {
    if (!showResultsBody) {
      setPopup((current) => (current === 'detailLanguage' ? null : current));
      setContextMenu(null);
    }
  }, [showResultsBody]);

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
  }, [standaloneVisible, showResultsBody]);

  const activeResult = activeItem === 'source' ? '' : (notice ? '' : cachedResults[activeIndex] ?? '');
  const activePartialError = activeItem === 'source' || retrying ? null : partial?.errors[activeIndex] ?? null;
  const displayedText = activeItem === 'source' ? draft : activeResult;
  const activeServiceError = activeItem === 'source' || partial !== null || !activeItemSupported
    || (failedRequest?.reuseTargetIndex !== undefined && failedRequest.reuseTargetIndex !== activeIndex)
    || (failedRequest?.mapping !== undefined && !failedRequest.mapping.slotIndices.includes(activeIndex))
    ? null
    : serviceError;
  const displayedPartialError = localizeTranslationError(activePartialError, t);
  const displayedServiceError = localizeTranslationError(activeServiceError, t);
  const taskStatus = displayedServiceError ?? (notice ? t(notice) : !activeItemSupported ? t('languageNotSupported') : null);
  const activeColumnPending = activeItem !== 'source' && (translating || retrying) && !activeResult && !activePartialError && !taskStatus;
  const serviceMeta = translationServices[activeEngine];
  const engineItems = availableTranslationServices(capabilities.appleTranslation);

  function itemCopyInfo(item: ResultItem): { text: string; canCopy: boolean } {
    const index = item === 'secondary' ? 1 : 0;
    const result = item === 'source' ? '' : (notice ? '' : cachedResults[index] ?? '');
    const partialError = item === 'source' ? null : partial?.errors[index] ?? null;
    const text = item === 'source' ? draft : result;
    const columnBusy = item !== 'source' && !result.trim() && (translating || retrying);
    const ready = showResultsBody && !debouncePending && !notice && !columnBusy && (
      item === 'source'
        ? Boolean(draft.trim())
        : Boolean(result.trim()) && !partialError
    );
    const canCopy = ready && native && !snapshot.storageError && Boolean(text.trim()) && capabilities.clipboardWrite;
    return { text, canCopy };
  }

  const { canCopy: showCopy } = itemCopyInfo(activeItem);
  const showPaste = showCopy && capabilities.autoPaste;

  async function copyCurrentItem(part: ResultItem = activeItem): Promise<boolean> {
    const { canCopy, text } = itemCopyInfo(part);
    if (!canCopy || copyingParts.current.has(part)) return false;
    setPopup(null);
    setContextMenu(null);
    copyingParts.current.add(part);
    const revision = copyPasteRevision.current;
    const epoch = feedbackEpoch.current;
    try {
      if (lastSlotMapping.current && part !== 'source') {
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
      const result = await invoke<ClipboardResult>('clipboard_text_paste', { text });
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
      if (!event.repeat) togglePopup(showResultsBody ? 'detailLanguage' : 'source');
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
        if (item && RESULT_ITEMS.includes(item)) {
          event.preventDefault();
          if (!event.repeat) {
            const bounds = event.target.getBoundingClientRect();
            openRowContextMenu(item, bounds.left, bounds.bottom);
          }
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
        selectResultItem(event.key === 'Home' ? 'primary' : 'source');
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
      if (!event.repeat) togglePopup(showResultsBody ? 'detailLanguage' : 'source');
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
    const targets = [next.primary, next.secondary];
    const sourceChanged = next.source !== current.source;
    const primaryChanged = next.primary !== current.primary;
    const secondaryChanged = next.secondary !== current.secondary;
    if (sourceChanged || (primaryChanged && secondaryChanged)) void translateText(text, next.source, targets);
    else if (primaryChanged) void translateText(text, next.source, targets, completedOutput.current ?? undefined, 0);
    else void translateText(text, next.source, targets, completedOutput.current ?? undefined, 1);
  };

  const activePickerLabel = t(activeItem === 'source' ? 'sourceLanguage' : activeItem === 'primary' ? 'primaryLanguage' : 'secondaryLanguage');
  const activePickerTooltip = t(activeItem === 'source' ? 'switchSourceLanguage' : activeItem === 'primary' ? 'switchPrimaryLanguage' : 'switchSecondaryLanguage');
  const activePickerValue = activeItem === 'source' ? source : activeItem === 'primary' ? primary : secondary;
  const activePickerValueLabel = activeItem === 'source' ? sourceLabel : activeItem === 'primary' ? primaryLabel : secondaryLabel;
  const activePickerItems = [
    ...(activeItem === 'source' ? [autoDetectOption(t)] : []),
    ...providerLanguages(effectiveEngine, activeItem === 'source' ? 'source' : 'target', t),
  ];
  const activePickerDescription = activeItem === 'source' && source === 'auto' && detectedSource
    ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}`
    : undefined;

  const resultsPreviewVisible = standaloneVisible && showResultsBody;
  const primaryResultText = cachedResults[0] ?? '';
  const secondaryResultText = cachedResults[1] ?? '';
  const primaryPreview = useMemo(
    () => (resultsPreviewVisible && !notice ? previewSingleLine(primaryResultText) : ''),
    [resultsPreviewVisible, notice, primaryResultText],
  );
  const secondaryPreview = useMemo(
    () => (resultsPreviewVisible && !notice ? previewSingleLine(secondaryResultText) : ''),
    [resultsPreviewVisible, notice, secondaryResultText],
  );
  const sourcePreview = useMemo(
    () => (resultsPreviewVisible ? previewSingleLine(draft) : ''),
    [resultsPreviewVisible, draft],
  );
  const slotServiceError = (slotIndex: number) => Boolean(
    serviceError
    && !cachedResults[slotIndex]
    && (failedRequest?.reuseTargetIndex === undefined || failedRequest.reuseTargetIndex === slotIndex)
    && (failedRequest?.mapping === undefined || failedRequest.mapping.slotIndices.includes(slotIndex)),
  );
  const primaryErrored = Boolean(showResultsBody && (partial?.errors[0] || slotServiceError(0) || (!primarySupported && hasNonEmptyDraft)));
  const secondaryErrored = Boolean(showResultsBody && (partial?.errors[1] || slotServiceError(1) || (!secondarySupported && hasNonEmptyDraft)));
  const sourceTabLabel = t('translateTabSource');
  const listRows = useMemo<{ id: ResultItem; preview: string; tag: string; errored: boolean }[]>(() => {
    if (!resultsPreviewVisible) return [];
    return [
      {
        id: 'primary',
        preview: primaryPreview,
        tag: primaryLabel,
        errored: primaryErrored,
      },
      {
        id: 'secondary',
        preview: secondaryPreview,
        tag: secondaryLabel,
        errored: secondaryErrored,
      },
      {
        id: 'source',
        preview: sourcePreview,
        tag: sourceTabLabel,
        errored: false,
      },
    ];
  }, [
    resultsPreviewVisible,
    primaryPreview,
    primaryLabel,
    primaryErrored,
    secondaryPreview,
    secondaryLabel,
    secondaryErrored,
    sourcePreview,
    sourceTabLabel,
  ]);

  const keyLabels = (binding: KeyBinding) => keycapLabels(binding, mac, t);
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
  const globalEntries: ShortcutEntry[] = capabilities.selection
    ? globalTranslationActions.flatMap((action) => windowShortcutEntry(action))
    : [];
  const primaryModSymbol = capabilities.primaryModifier === 'meta' ? '⌘' : 'Ctrl';
  const standaloneShortcutGroups: ShortcutGroup[] = ([
    {
      id: 'window',
      title: t('hotkeyGroupWindowGlobal'),
      items: [
        ...globalEntries,
        { key: 'navigate', label: t('switchItem'), chords: [['↑', '↓']] },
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
        ...windowShortcutEntry('focusSearch'),
        { key: 'hide', label: t('hideWindow'), chords: [['Esc']] },
        ...windowShortcutEntry('pin'),
        ...windowShortcutEntry('openSettings'),
      ],
    },
    {
      id: 'quick-translate',
      title: t('quickTranslate'),
      items: [
        { key: 'switch-service', label: t('switchTranslationService'), chords: [['Tab']] },
        { key: 'switch-language', label: t('switchLanguage'), chords: [[primaryModSymbol, 'O']] },
      ],
    },
  ] satisfies ShortcutGroup[]).filter((group) => group.items.length > 0);

  const shellStyle = {
    '--history-width': `${state.clipboardWidth}px`,
    '--translation-width': `${state.translationWidth}px`,
    '--history-extent': `${state.clipboardExtent}px`,
    '--translation-extent': `${state.rightExtent}px`,
    '--clipboard-detail-width': `${state.clipboardDetailWidth}px`,
  } as CSSProperties;

  return <div className={cn('translation-shell', state.clipboardVisible && 'with-history', !rightVisible && 'history-only')} data-detail-side={state.clipboardDetailSide ?? 'right'} style={shellStyle}>
    {!capabilities.nativeHistory && <div className="history-clip" style={clipboardWidthChanged ? { transition: 'none' } : undefined} hidden={!state.clipboardVisible && state.clipboardExtent === 0} aria-hidden={!state.clipboardVisible} inert={!state.clipboardVisible}>
      <Suspense fallback={null}>
        <LazyRecordsWorkspace t={t} snapshot={snapshot} command={command} native={native} activity={activity} />
      </Suspense>
    </div>}
    <div className="translation-clip" hidden={!capabilities.nativeHistory && !rightVisible && state.rightExtent === 0} aria-hidden={!rightVisible} inert={!rightVisible}>
      <div hidden={!clipboardRightVisible} className="clipboard-right-panes">
        <div hidden={!state.clipboardDetailVisible} className="clipboard-detail-slot">
          {detailEverOpened && <Suspense fallback={null}>
            <LazyClipboardDetail t={t} snapshot={snapshot} command={command} native={native} activity={activity} cacheClearEpoch={cacheClearEpoch} />
          </Suspense>}
        </div>
      </div>
      <section hidden={!standaloneVisible} className="translation-panel" data-pinned={state.translationPinned || undefined} data-tauri-drag-region="deep" aria-label={t('translation')} tabIndex={-1}
        onKeyDown={keydown}
        onKeyDownCapture={(event) => {
          if (primaryPressed(event)) {
            keydown(event);
            if (event.defaultPrevented) event.stopPropagation();
          }
        }}>
        <ClipboardFeedbackToast notice={feedback} t={t} onExpired={handleFeedbackExpired} />
        <ActivityBeam label={t('working')} active={standaloneVisible && (standalonePending > 0 || retrying)} delay={0} />
        <div className="drag-strip" data-tauri-drag-region />
        <header className="source-bar" data-detected-language={detectedSource ?? undefined} data-tauri-drag-region>
          <textarea
            ref={input}
            className="source-input"
            aria-label={t('sourceLabel')}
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
              userPickedItem.current = false;
              const next = event.target.value;
              normalizedCaret.current = displaySource(next) === next ? null : displaySource(next.slice(0, event.target.selectionStart)).length;
              const edited = editSource(draft, next);
              if (!edited.trim()) {
                setActiveItem('primary');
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
          {draft.length > 0 && (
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
                  <span className="translation-result-preview">{row.preview}</span>
                  <span className="translation-result-lang" data-tooltip={row.tag} data-tooltip-side="top" data-tooltip-overflow="true">{row.tag}</span>
                </button>
              ))}
            </div>
            <div className="translation-detail history-panel" data-translate-view="true">
              <HistoryList
                scrollOnly
                active={standaloneVisible}
                contentKey={`${activeItem}:${activeColumnPending}:${completedOutputState?.id ?? ''}:${partial?.id ?? ''}:${activePartialError ?? ''}:${taskStatus ?? ''}:${notice ?? ''}:${displayedText.length}:${draftRevision}`}
                scrollLabel={activeItem === 'source' ? t('scrollSourceAria') : t('scrollTranslationAria')}
                list={detailList}
                pinnedList={detailPinned}
                pinned={[]}
                onNearEnd={() => {}}
              >
                <div className="clipboard-translate-result" role="region" aria-busy={activeColumnPending || undefined} aria-label={activeItem === 'source' ? t('sourceLabel') : activeItem === 'secondary' ? t('secondaryLanguage') : t('primaryLanguage')}>
                  {displayedText && <div className="clipboard-detail-text" data-tauri-drag-region="false">{displayedText}</div>}
                  {activeColumnPending && <div className="translation-detail-skeleton" aria-hidden="true"><span /><span /><span /></div>}
                  {activePartialError && <div className="result-error" data-tauri-drag-region="false">
                    <span role="alert">{displayedPartialError}</span>
                    <div className="translation-error-actions">
                      {languagePackAction(activePartialError)}
                      {showCurrentRetry && <button type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation()}>{t(retrying ? 'translationRetrying' : 'retry')}</button>}
                      {retryElsewhere}
                    </div>
                  </div>}
                  {activeItem !== 'source' && taskStatus && !activeResult && !activePartialError && <div className="translation-status" data-tauri-drag-region="false">
                    <span role={activeServiceError ? 'alert' : 'status'}>{taskStatus}</span>
                    {activeServiceError && (languagePackAction(activeServiceError) || retryCurrent || retryElsewhere.length > 0) && (
                      <div className="translation-error-actions">
                        {languagePackAction(activeServiceError)}{retryCurrent}{retryElsewhere}
                      </div>
                    )}
                  </div>}
                  {activeItem !== 'source' && taskStatus && activeResult && !activePartialError && <div className="translation-status with-results" data-tauri-drag-region="false">
                    <span role={activeServiceError ? 'alert' : 'status'}>{taskStatus}</span>
                    {activeServiceError && (languagePackAction(activeServiceError) || retryCurrent || (!partial && retryElsewhere.length > 0)) && (
                      <div className="translation-error-actions">
                        {languagePackAction(activeServiceError)}{retryCurrent}{!partial && retryElsewhere}
                      </div>
                    )}
                  </div>}
                  {activeItem === 'source' && notice && <div className="translation-status with-results" data-tauri-drag-region="false">
                    <span role="status">{t(notice)}</span>
                  </div>}
                </div>
              </HistoryList>
            </div>
          </div>
        ) : (
          <div className="translation-empty" data-state={isWaitingTranslation ? 'loading' : 'empty'} data-tauri-drag-region>
            {serviceError || notice ? (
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
            {showResultsBody && (
              <span className="history-action" data-action="language">
                <SearchableDropdown
                  value={activePickerValue}
                  onChange={(value) => changeLanguage(activeItem, value)}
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
    {!capabilities.nativeHistory && state.clipboardVisible && clipboardRightVisible && <HistoryDivider t={t} width={state.clipboardWidth} detailSide={state.clipboardDetailSide} command={command}
      onStart={() => closePopup(true)} />}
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
