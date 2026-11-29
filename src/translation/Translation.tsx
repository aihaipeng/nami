import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { flushSync } from 'react-dom';
import { listen } from '@tauri-apps/api/event';
import { ChevronsUpDown, CircleCheck, ClipboardPaste, Globe, Square, Volume2, X } from 'lucide-react';
import { AnimatePresence, useIsPresent, useReducedMotion } from 'motion/react';
import type { ViewProps } from '../App';
import { ActionTooltipHost } from '../shared/ActionTooltip';
import { ActivityBeam } from '../shared/ActivityBeam';
import { createOutsideInteractionSwallower, ShortcutsPopover, type ShortcutEntry, type ShortcutGroup } from '../shared/HistoryFooter';
import { HistoryList } from '../shared/HistoryList';
import { AnimatedDetailAction } from '../shared/RecordActions';
import { SearchableDropdown, ServiceMark } from '../shared/SearchableDropdown';
import { autoDetectOption, languageName, providerLanguages, supportsLanguage, type TranslationEngine as Engine } from '../shared/languages';
import { appleLanguagePackMissing, availableTranslationServices, localizeTranslationError, translationRetryServices, translationServices } from '../shared/translationServices';
import { inputWithinLimits } from '../shared/input';
import { displaySource, dragSourceSelection, editSource, sourceDragDelta } from '../shared/source';
import { editsText, globalTranslationActions, keycapLabels, matchesBinding, modifierKey, shortcutTitles, type KeyBinding, type ShortcutAction } from '../shared/shortcuts';
import { translationShortcutEnabled, type ClipboardResult, type TranslationOutput, type TranslationPreferences } from '../shared/contracts';
import { useActionDone } from '../shared/useActionDone';
import { isSpeakableLanguage, useSpeechPlayback } from '../shared/useSpeechPlayback';
import { cn } from '../lib/utils';
import { ClipboardDetail } from '../clipboard/ClipboardDetail';
import { RecordsWorkspace } from '../shared/RecordsWorkspace';
import { useClipboardRightKeyBridge } from '../shared/clipboardRightKeys';
import { useRecordsPreviewShortcut } from '../shared/recordPreviewShortcut';
import { HistoryDivider } from './HistoryDivider';
import { HistoryIcon } from './HistoryIcon';

type Popup = 'source' | 'detailLanguage' | 'engine';
type ResultItem = 'primary' | 'secondary' | 'source';
type TranslationRequest = { text: string; source: string; targets: string[] };
type TargetMapping = { totalTargets: number; targetLanguages: string[]; slotIndices: number[] };
type PartialTranslation = { id: string; translations: string[]; sourceLanguage: string; errors: (string | null)[] };

const RESULT_ITEMS: readonly ResultItem[] = ['primary', 'secondary', 'source'];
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
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [shortcutsClosing, setShortcutsClosing] = useState(false);
  const [cachedResults, setCachedResults] = useState<string[]>([]);
  const [completedOutputState, setCompletedOutputState] = useState<TranslationOutput | null>(null);
  const [supportedSpeechLanguages, setSupportedSpeechLanguages] = useState<string[]>([]);

  const requestRevision = useRef(0);
  const copyPasteRevision = useRef(0);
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
  const sourceDrag = useRef({ active: false, moved: false, taken: false, anchor: 0, startPointer: 0, pointer: 0, frame: 0 });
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

  const state = snapshot.window;
  const standaloneVisible = state.standaloneTranslationVisible;
  const standaloneVisibleRef = useRef(standaloneVisible);
  standaloneVisibleRef.current = standaloneVisible;
  const translationPinnedRef = useRef(state.translationPinned);
  translationPinnedRef.current = state.translationPinned;
  const clipboardRightVisible = state.clipboardVisible && state.clipboardDetailVisible;
  const rightVisible = standaloneVisible || clipboardRightVisible;
  const reduceMotion = useReducedMotion();
  const capabilities = snapshot.capabilities;
  const mac = capabilities.platform === 'macos';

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
    setShortcutsClosing(false);
    setShortcutsOpen(true);
  }

  function closePopup(immediate = true) {
    setPopup(null);
    if (shortcutsOpen || shortcutsClosing) closeShortcuts(immediate);
  }

  const { speechState, voiceRefreshSeq, stopSpeech, speak } = useSpeechPlayback({
    native,
    enabled: capabilities.speech,
    active: standaloneVisible,
  });

  const { doneKey, run: runAction } = useActionDone(`${standaloneVisible}:${activeItem}:${draft}`);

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

  const effectiveEngine: Engine = sessionEngine ?? snapshot.translationEngine;
  const sourceSupported = supportsLanguage(effectiveEngine, 'source', source);
  const primarySupported = supportsLanguage(effectiveEngine, 'target', primary);
  const secondarySupported = supportsLanguage(effectiveEngine, 'target', secondary);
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
    detailList.current?.scrollTo(0, 0);
  }, [activeItem, draft, cachedResults, partial?.id, standaloneVisible]);

  useEffect(() => () => {
    ++copyPasteRevision.current;
    outsideSwallower.current?.clear();
    window.clearTimeout(shortcutsCloseTimer.current);
    window.clearTimeout(announceTimer.current);
    cancelAnimationFrame(announceFrame.current);
    if (debounceTimer.current !== null) {
      window.clearTimeout(debounceTimer.current);
      debounceTimer.current = null;
    }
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
    stopSpeech();
    cancelRequest();
    setCachedResults([]);
    setServiceError(null);
    setServiceErrorKind(null);
    setDetectedSource(null);
    if (standaloneVisibleRef.current && draftRef.current.trim()) {
      void translateText(draftRef.current, sourceRef.current, [primaryRef.current, secondaryRef.current], undefined, undefined, snapshot.translationEngine);
    }
  }, [snapshot.translationEngine, stopSpeech]);

  const wasStandaloneVisible = useRef(standaloneVisible);
  useEffect(() => {
    if (wasStandaloneVisible.current && !standaloneVisible) {
      clearDebounce();
      stopSpeech();
      cancelRequest();
      clearAnnouncement();
      setSessionEngine(null);
      sessionEngineRef.current = null;
      userPickedItem.current = false;
      setActiveItem('primary');
    }
    wasStandaloneVisible.current = standaloneVisible;
  }, [standaloneVisible, stopSpeech]);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const remove = listen<TranslationPreferences>('translation_preferences_changed', ({ payload }) => {
      if (!disposed) applyPreferences.current(payload);
    });
    return () => { disposed = true; void remove.then((unlisten) => unlisten()); };
  }, [native]);

  useEffect(() => {
    if (standaloneVisible) input.current?.focus({ preventScroll: true });
  }, [standaloneVisible, state.standaloneFocus]);

  useLayoutEffect(() => {
    if (normalizedCaret.current === null) return;
    input.current?.setSelectionRange(normalizedCaret.current, normalizedCaret.current);
    normalizedCaret.current = null;
  }, [draft]);

  useEffect(() => {
    setPopup(null);
    window.clearTimeout(shortcutsCloseTimer.current);
    shortcutsCloseTimer.current = undefined;
    setShortcutsOpen(false);
    setShortcutsClosing(false);
  }, [snapshot.locale, state.clipboardWidth, standaloneVisible]);
  useEffect(() => () => { sourceDrag.current.active = false; cancelAnimationFrame(sourceDrag.current.frame); }, []);
  useEffect(() => {
    const close = () => {
      setPopup(null);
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
      input.current?.focus({ preventScroll: true });
    };
    document.addEventListener('pointerdown', onOutside, true);
    return () => document.removeEventListener('pointerdown', onOutside, true);
  }, [shortcutsOpen, reduceMotion]);

  const resolvedSourceLanguage = source === 'auto' ? detectedSource : source;
  const speechCandidatesKey = [...new Set(
    [resolvedSourceLanguage, primary, secondary].filter(isSpeakableLanguage),
  )].join(',');

  const consumedVoiceRefreshSeq = useRef(voiceRefreshSeq);
  useEffect(() => {
    const forceRefresh = consumedVoiceRefreshSeq.current !== voiceRefreshSeq;
    if (forceRefresh) consumedVoiceRefreshSeq.current = voiceRefreshSeq;
    if (!native || !capabilities.speech || !standaloneVisible) {
      setSupportedSpeechLanguages([]);
      return;
    }
    const languages = speechCandidatesKey ? speechCandidatesKey.split(',') : [];
    if (languages.length === 0) {
      setSupportedSpeechLanguages([]);
      return;
    }
    let cancelled = false;
    void invoke<string[]>('speech_supported_languages', forceRefresh ? { languages, refresh: true } : { languages })
      .then((supported) => {
        if (!cancelled) setSupportedSpeechLanguages(Array.isArray(supported) ? supported : []);
      })
      .catch(() => {
        if (!cancelled) setSupportedSpeechLanguages([]);
      });
    return () => { cancelled = true; };
  }, [native, capabilities.speech, standaloneVisible, speechCandidatesKey, voiceRefreshSeq]);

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
      const style = getComputedStyle(field);
      const font = style.font || `${style.fontSize} ${style.fontFamily}`;
      dragSourceSelection(field, {
        pointerX: drag.pointer, left: rect.left, right: rect.right,
        paddingLeft: Number.parseFloat(style.paddingLeft) || 0,
        anchor: drag.anchor, width: (prefix) => sourcePrefixWidth(font, prefix),
      });
    }
    drag.frame = requestAnimationFrame(stepSourceDrag);
  }

  function beginSourceDrag(event: PointerEvent<HTMLTextAreaElement>) {
    if (event.button !== 0 || event.detail > 1 || composing.current) return;
    const drag = sourceDrag.current;
    drag.active = true; drag.moved = false; drag.taken = false; drag.startPointer = event.clientX; drag.pointer = event.clientX;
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
    drag.active = false; drag.moved = false;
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
    if (!supportsLanguage(targetEngine, 'source', sourceLanguage)) return;
    const supportedIndices = targetLanguages.reduce<number[]>((indices, target, index) => {
      if (supportsLanguage(targetEngine, 'target', target)) indices.push(index);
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
  const retryServices = currentRetryEngine && retryRequest
    ? translationRetryServices(capabilities.appleTranslation, currentRetryEngine, retryRequest.source,
      retryRequest.targets.filter((_, index) => {
        if (!partial) return true;
        const slotIndex = partialTicket.current?.mapping?.slotIndices[index] ?? index;
        return Boolean(partial.errors[slotIndex]);
      }))
    : [];

  function retryTranslation(engine?: Engine) {
    const ticket = partialTicket.current;
    if (retrying || snapshot.storageError) return;
    stopSpeech();
    if (ticket && ticket.id === partial?.id && !ticket.pending) {
      ticket.pending = true;
      setRetrying(true); setServiceError(null); setServiceErrorKind(null);
      input.current?.focus({ preventScroll: true });
      void runTranslation(ticket.request, ++requestRevision.current, { retryId: ticket.id, ...(engine ? { retryEngine: engine } : {}) }, ticket.mapping);
    } else if (failedRequest) {
      const targetEngine = engine ?? failedRequest.engine;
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
          input.current?.focus({ preventScroll: true });
          void translateText(draftRef.current, nextSource, fullTargets, undefined, undefined, targetEngine);
          return;
        }
      }
      setRetrying(true); setServiceError(null); setServiceErrorKind(null); setFailedRequest(null);
      if (engine) {
        setSessionEngine(engine);
        sessionEngineRef.current = engine;
      }
      input.current?.focus({ preventScroll: true });
      void runTranslation(failedRequest.request, ++requestRevision.current, {
        retryEngine: targetEngine,
        ...(failedRequest.reuseTargetIndex !== undefined ? { reuseTargetIndex: failedRequest.reuseTargetIndex } : {}),
      }, failedRequest.mapping);
    }
  }

  const languagePackAction = (error: string | null | undefined) => capabilities.appleTranslation && appleLanguagePackMissing(error) &&
    <button type="button" onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button>;
  const retryCurrent = !partial && failedRequest &&
    <button type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation(failedRequest.engine)}>{t(retrying ? 'translationRetrying' : 'retry')}</button>;
  const retryElsewhere = retryServices.map(({ code, retry }) => <button key={code} type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation(code)}>
    {t(retry)}
  </button>);

  receiveSelection.current = (context) => {
    setPopup(null);
    clearDebounce();
    stopSpeech();
    completedOutput.current = null;
    setCompletedOutputState(null);
    lastSlotMapping.current = undefined;
    cancelRequest();
    normalizedCaret.current = null;
    userPickedItem.current = false;
    setActiveItem('primary');
    setSessionEngine(null);
    sessionEngineRef.current = null;
    const preferred = preferencesRef.current;
    setDraft(context.text);
    setSource(preferred.sourceLanguage);
    setDetectedSource(null);
    setPrimary(preferred.primaryLanguage);
    setSecondary(preferred.secondaryLanguage);
    setCachedResults([]);
    setNotice(null);
    draftRef.current = context.text;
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
    stopSpeech();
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

  function selectEngine(nextEngine: Engine) {
    setPopup(null);
    stopSpeech();
    const currentIndex = activeItem === 'secondary' ? 1 : 0;
    const currentActiveEngine: Engine = (activeItem !== 'source'
      ? (completedOutputState?.translation.targetEngines?.[currentIndex]
        ?? completedOutputState?.translation.engine
        ?? partialEngine
        ?? failedRequest?.engine)
      : (completedOutputState?.translation.engine
        ?? partialEngine
        ?? failedRequest?.engine)) ?? effectiveEngine;
    if (nextEngine === currentActiveEngine && !serviceError && !partial) return;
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
      void translateText(draftRef.current, nextSource, [primaryRef.current, secondaryRef.current], undefined, undefined, nextEngine);
    } else {
      setServiceError(null);
      setServiceErrorKind(null);
    }
  }

  function clearDraft() {
    completedOutput.current = null;
    setCompletedOutputState(null);
    lastSlotMapping.current = undefined;
    clearDebounce();
    stopSpeech();
    cancelRequest();
    setServiceError(null);
    setServiceErrorKind(null);
    setDetectedSource(null);
    setNotice(null);
    setCachedResults([]);
    userPickedItem.current = false;
    setActiveItem('primary');
    setDraft('');
    draftRef.current = '';
    input.current?.focus({ preventScroll: true });
  }

  function selectResultItem(next: ResultItem, options?: { focusRow?: boolean; keepRowFocus?: boolean }) {
    closePopup();
    userPickedItem.current = true;
    if (next !== activeItemRef.current) {
      stopSpeech();
      setActiveItem(next);
    }
    if (options?.focusRow) {
      resultsList.current?.querySelector<HTMLButtonElement>(`.translation-result-row[data-item="${next}"]`)?.focus({ preventScroll: true });
    } else if (!options?.keepRowFocus && document.activeElement !== input.current) {
      input.current?.focus({ preventScroll: true });
    }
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
    const focusRow = document.activeElement instanceof HTMLButtonElement && document.activeElement.classList.contains('translation-result-row');
    selectResultItem(next, { focusRow });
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
    }
  }, [showResultsBody]);

  const activeIndex = activeItem === 'secondary' ? 1 : 0;
  const activeResult = activeItem === 'source' ? '' : (notice ? '' : cachedResults[activeIndex] ?? '');
  const activePartialError = activeItem === 'source' ? null : partial?.errors[activeIndex] ?? null;
  const displayedText = activeItem === 'source' ? draft : activeResult;
  const activeServiceError = activeItem === 'source' || partial !== null || !activeItemSupported
    || (failedRequest?.reuseTargetIndex !== undefined && failedRequest.reuseTargetIndex !== activeIndex)
    || (failedRequest?.mapping !== undefined && !failedRequest.mapping.slotIndices.includes(activeIndex))
    ? null
    : serviceError;
  const displayedPartialError = localizeTranslationError(activePartialError, t);
  const displayedServiceError = localizeTranslationError(activeServiceError, t);
  const taskStatus = displayedServiceError ?? (notice ? t(notice) : !activeItemSupported ? t('languageNotSupported') : null);
  const activeColumnPending = activeItem !== 'source' && translating && !activeResult && !activePartialError && !taskStatus;
  const activeColumnBusy = activeItem !== 'source' && !activeResult.trim() && (translating || retrying);
  const activeEngine: Engine = (activeItem !== 'source'
    ? (completedOutputState?.translation.targetEngines?.[activeIndex]
      ?? completedOutputState?.translation.engine
      ?? partialEngine
      ?? failedRequest?.engine)
    : (completedOutputState?.translation.engine
      ?? partialEngine
      ?? failedRequest?.engine)) ?? effectiveEngine;
  const serviceMeta = translationServices[activeEngine];
  const engineItems = availableTranslationServices(capabilities.appleTranslation);

  const contentActionsReady = showResultsBody && !debouncePending && !notice && !activeColumnBusy && (
    activeItem === 'source'
      ? Boolean(draft.trim())
      : Boolean(activeResult.trim()) && !activePartialError
  );
  const canCopy = native && Boolean(displayedText.trim()) && capabilities.clipboardWrite;
  const canPaste = native && Boolean(displayedText.trim()) && capabilities.autoPaste && capabilities.clipboardWrite;
  const showCopy = contentActionsReady && canCopy;
  const showPaste = contentActionsReady && canPaste;

  const activeSpeechLanguage = activeItem === 'source'
    ? resolvedSourceLanguage
    : activeItem === 'secondary'
      ? secondary
      : primary;
  const hasFinishedForSpeech = showResultsBody && !debouncePending && !notice && !activeColumnBusy && (
    activeItem === 'source'
      ? Boolean(draft.trim()) && (completedOutputState !== null || partial !== null || source !== 'auto')
      : Boolean(activeResult.trim()) && !activePartialError
  );
  const canSpeak = native
    && capabilities.speech
    && hasFinishedForSpeech
    && isSpeakableLanguage(activeSpeechLanguage)
    && supportedSpeechLanguages.includes(activeSpeechLanguage);
  const isSpeakingHere = speechState.speaking
    && speechState.scope === 'standalone'
    && speechState.tab === activeItem;

  function toggleSpeech() {
    if (!native || !capabilities.speech) return;
    if (isSpeakingHere) {
      stopSpeech();
      return;
    }
    if (!canSpeak || !isSpeakableLanguage(activeSpeechLanguage)) return;
    void speak({
      text: displayedText,
      language: activeSpeechLanguage,
      scope: 'standalone',
      recordId: null,
      tab: activeItem,
    });
  }

  async function copyCurrentItem(options?: { hideAfterCopy?: boolean }): Promise<boolean> {
    const part = activeItem;
    if (!showCopy || copyingParts.current.has(part)) return false;
    setPopup(null);
    copyingParts.current.add(part);
    const revision = copyPasteRevision.current;
    const text = displayedText;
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
      if (options?.hideAfterCopy && !translationPinnedRef.current && standaloneVisibleRef.current) {
        closePopup(true);
        clearDebounce();
        stopSpeech();
        void command('window_hide', { region: 'translation', copyHud: true });
      } else {
        announce(t('copiedToClipboard'));
      }
      return true;
    } catch {
      return false;
    } finally {
      copyingParts.current.delete(part);
    }
  }

  async function pasteCurrentItem(): Promise<boolean> {
    if (!showPaste) return false;
    setPopup(null);
    const revision = copyPasteRevision.current;
    const text = displayedText;
    try {
      const result = await invoke<ClipboardResult>('clipboard_text_paste', { text });
      const dispatched = copyPasteRevision.current === revision && result.status === 'dispatched';
      if (dispatched) announce(t('pastedToApp'));
      return dispatched;
    } catch {
      return false;
    }
  }

  function hasActiveTextSelection(): boolean {
    const field = input.current;
    if (field && document.activeElement === field) {
      return field.selectionStart !== field.selectionEnd;
    }
    return Boolean(window.getSelection()?.toString());
  }

  function focusInput(selectAll = false) {
    closePopup();
    input.current?.focus({ preventScroll: true });
    if (selectAll) input.current?.select();
  }

  function togglePin() {
    closePopup();
    void command('window_pin', { region: 'translation', pinned: !state.translationPinned });
    input.current?.focus({ preventScroll: true });
  }

  function toggleShortcutsPopover() {
    if (shortcutsOpen) {
      closeShortcuts();
      input.current?.focus({ preventScroll: true });
    } else {
      openShortcuts();
    }
  }

  function handleStandaloneKeydown(event: globalThis.KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || composing.current || event.keyCode === 229) return;
    if (event.key === 'Escape' && (popup || shortcutsOpen)) {
      event.preventDefault();
      closePopup(false);
      input.current?.focus({ preventScroll: true });
      return;
    }
    const isCopyKey = primaryPressed(event)
      && !event.altKey
      && !event.shiftKey
      && !(event.metaKey && event.ctrlKey)
      && (event.code === 'KeyC' || event.key.toLowerCase() === 'c');
    if (isCopyKey) {
      if (popup || shortcutsOpen || hasActiveTextSelection()) return;
      if (showCopy) {
        event.preventDefault();
        if (!event.repeat) void runAction('copy', copyCurrentItem, { lockWhileDone: true });
      }
      return;
    }
    if (editsText(event)) return;
    if (showResultsBody && !popup && !shortcutsOpen && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        cycleResultItem(event.key === 'ArrowDown' ? 1 : -1);
        return;
      }
      if ((event.key === 'Home' || event.key === 'End') && event.target instanceof HTMLButtonElement && event.target.classList.contains('translation-result-row')) {
        event.preventDefault();
        selectResultItem(event.key === 'Home' ? 'primary' : 'source', { focusRow: true });
        return;
      }
    }
    const isEnterKey = event.key === 'Enter' || event.code === 'Enter' || event.code === 'NumpadEnter';
    const isPlainEnter = !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && isEnterKey;
    const isPrimaryEnter = primaryPressed(event)
      && !event.altKey
      && !event.shiftKey
      && !(event.metaKey && event.ctrlKey)
      && isEnterKey;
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
      if (!event.repeat && showCopy) {
        void runAction('copy', () => copyCurrentItem({ hideAfterCopy: true }), { lockWhileDone: true });
      }
      return;
    }
    if (!popup && !shortcutsOpen && isPrimaryEnter) {
      event.preventDefault();
      if (!event.repeat && showPaste) {
        void runAction('paste', pasteCurrentItem, { lockWhileDone: true });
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
    } else if (event.key === 'Escape' || matchesBinding({ code: 'KeyW', modifiers: [capabilities.primaryModifier] }, event)) {
      event.preventDefault();
      closePopup(true);
      clearDebounce();
      stopSpeech();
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
  useEffect(() => {
    if (!standaloneVisible) return;
    const onWindowKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const target = event.target;
      if (target instanceof Element && target.closest('.translation-panel, .floating-panel, .history-clip, .clipboard-right-panes')) return;
      standaloneKeydownRef.current(event);
    };
    window.addEventListener('keydown', onWindowKeyDown);
    return () => window.removeEventListener('keydown', onWindowKeyDown);
  }, [standaloneVisible]);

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
  const activeCopyTooltip = t(activeItem === 'source' ? 'copyTranslateSource' : activeItem === 'primary' ? 'copyTranslatePrimary' : 'copyTranslateSecondary');
  const activePasteTooltip = t(activeItem === 'source' ? 'pasteTranslateSource' : activeItem === 'primary' ? 'pasteTranslatePrimary' : 'pasteTranslateSecondary');
  const activeSpeakTooltip = t(activeItem === 'source' ? 'speakTranslateSource' : activeItem === 'primary' ? 'speakTranslatePrimary' : 'speakTranslateSecondary');
  const activePickerValue = activeItem === 'source' ? source : activeItem === 'primary' ? primary : secondary;
  const activePickerValueLabel = activeItem === 'source' ? sourceLabel : activeItem === 'primary' ? primaryLabel : secondaryLabel;
  const activePickerItems = [
    ...(activeItem === 'source' ? [autoDetectOption(t)] : []),
    ...providerLanguages(effectiveEngine, activeItem === 'source' ? 'source' : 'target', t),
  ];
  const activePickerDescription = activeItem === 'source' && source === 'auto' && detectedSource
    ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}`
    : undefined;

  const slotServiceError = (slotIndex: number) => Boolean(
    serviceError
    && !cachedResults[slotIndex]
    && (failedRequest?.reuseTargetIndex === undefined || failedRequest.reuseTargetIndex === slotIndex)
    && (failedRequest?.mapping === undefined || failedRequest.mapping.slotIndices.includes(slotIndex)),
  );
  const listRows: { id: ResultItem; preview: string; tag: string; errored: boolean }[] = [
    {
      id: 'primary',
      preview: notice ? '' : previewSingleLine(cachedResults[0] ?? ''),
      tag: primaryLabel,
      errored: Boolean(partial?.errors[0] || slotServiceError(0) || (!primarySupported && draft.trim())),
    },
    {
      id: 'secondary',
      preview: notice ? '' : previewSingleLine(cachedResults[1] ?? ''),
      tag: secondaryLabel,
      errored: Boolean(partial?.errors[1] || slotServiceError(1) || (!secondarySupported && draft.trim())),
    },
    {
      id: 'source',
      preview: previewSingleLine(draft),
      tag: t('translateTabSource'),
      errored: false,
    },
  ];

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
  const standaloneShortcutGroups: ShortcutGroup[] = ([
    {
      id: 'browse',
      title: t('hotkeyGroupBrowsePaste'),
      items: [
        ...(capabilities.clipboardWrite
          ? [{
            key: 'copy',
            label: t('copy'),
            chords: [keyLabels({ code: 'Enter', modifiers: [] })],
          }] : []),
        ...(capabilities.autoPaste && capabilities.clipboardWrite
          ? [{
            key: 'paste',
            label: t('clipboardMenuPaste'),
            chords: [keyLabels({ code: 'Enter', modifiers: [capabilities.primaryModifier] })],
          }] : []),
        { key: 'navigate', label: t('switchTranslationResult'), chords: [['↑'], ['↓']] },
      ],
    },
    {
      id: 'window',
      title: t('hotkeyGroupWindowGlobal'),
      items: [
        ...windowShortcutEntry('focusSearch'),
        { key: 'hide', label: t('hideWindow'), chords: [['Esc'], [mac ? '⌘' : 'Ctrl', 'W']] },
        ...windowShortcutEntry('pin'),
        ...globalEntries,
        ...windowShortcutEntry('openSettings'),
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

  return <div className={cn('translation-shell', state.clipboardVisible && 'with-history', !rightVisible && 'history-only')} style={shellStyle}>
    {!capabilities.nativeHistory && <div className="history-clip" style={clipboardWidthChanged ? { transition: 'none' } : undefined} hidden={!state.clipboardVisible && state.clipboardExtent === 0} aria-hidden={!state.clipboardVisible} inert={!state.clipboardVisible}>
      <RecordsWorkspace t={t} snapshot={snapshot} command={command} native={native} activity={activity} />
    </div>}
    <div className="translation-clip" hidden={!capabilities.nativeHistory && !rightVisible && state.rightExtent === 0} aria-hidden={!rightVisible} inert={!rightVisible}>
      <div hidden={!clipboardRightVisible} className="clipboard-right-panes">
        <div hidden={!state.clipboardDetailVisible} className="clipboard-detail-slot">
          <ClipboardDetail t={t} snapshot={snapshot} command={command} native={native} activity={activity} />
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
        <ActivityBeam label={t('working')} active={standaloneVisible && standalonePending > 0} />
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
              completedOutput.current = null;
              setCompletedOutputState(null);
              lastSlotMapping.current = undefined;
              stopSpeech();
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
              setDraft(edited);
              draftRef.current = edited;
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
              onOpenChange={(open) => { if (open) closeShortcuts(true); setPopup(open ? 'source' : null); }}
              selectFocusTarget={input}
            />
            <button
              type="button"
              className="icon-button translation-pin"
              aria-label={t(state.translationPinned ? 'unpinTranslation' : 'pinTranslation')}
              aria-pressed={state.translationPinned}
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
                  onClick={(event) => selectResultItem(row.id, {
                    keepRowFocus: event.detail === 0 && document.activeElement === event.currentTarget,
                  })}
                >
                  <span className="translation-result-preview">{row.preview}</span>
                  <span className="translation-result-lang" data-tooltip={row.tag} data-tooltip-side="top" data-tooltip-overflow="true">{row.tag}</span>
                </button>
              ))}
            </div>
            <div className="translation-detail history-panel" data-translate-view="true">
              <HistoryList scrollOnly active={standaloneVisible} scrollLabel={activeItem === 'source' ? t('scrollSourceAria') : t('scrollTranslationAria')} list={detailList} pinnedList={detailPinned} pinned={[]} onNearEnd={() => {}}>
                <div className="clipboard-translate-result" role="region" aria-busy={activeColumnPending || undefined} aria-label={activeItem === 'source' ? t('sourceLabel') : activeItem === 'secondary' ? t('secondaryLanguage') : t('primaryLanguage')}>
                  {displayedText && <div className="clipboard-detail-text" data-tauri-drag-region="false">{displayedText}</div>}
                  {activeColumnPending && <div className="translation-detail-skeleton" aria-hidden="true"><span /><span /><span /></div>}
                  {activePartialError && <div className="result-error" data-tauri-drag-region="false">
                    <span role="alert">{displayedPartialError}</span>
                    <div className="translation-error-actions">
                      {languagePackAction(activePartialError)}
                      <button type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation()}>{t(retrying ? 'translationRetrying' : 'retry')}</button>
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
              menuWidth={232}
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
              onOpenChange={(open) => { if (open) closeShortcuts(true); setPopup(open ? 'engine' : null); }}
              selectFocusTarget={input}
            />
          </div>
          <div className="translation-footer-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false">
            <AnimatePresence initial={false}>
              {showCopy && <AnimatedDetailAction key="copy" actionId="copy" reduceMotion={reduceMotion}>
                <StandaloneActionButton
                  className={doneKey === 'copy' ? 'icon-button record-copied' : 'icon-button'}
                  label={activeCopyTooltip}
                  onClick={() => { void runAction('copy', copyCurrentItem, { lockWhileDone: true }); }}
                >
                  {doneKey === 'copy' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <HistoryIcon name="doc.on.doc" />}
                </StandaloneActionButton>
              </AnimatedDetailAction>}
              {showPaste && <AnimatedDetailAction key="paste" actionId="paste" reduceMotion={reduceMotion}>
                <StandaloneActionButton
                  className={doneKey === 'paste' ? 'icon-button record-copied' : 'icon-button'}
                  label={activePasteTooltip}
                  onClick={() => { void runAction('paste', pasteCurrentItem, { lockWhileDone: true }); }}
                >
                  {doneKey === 'paste' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <ClipboardPaste aria-hidden="true" />}
                </StandaloneActionButton>
              </AnimatedDetailAction>}
              {(canSpeak || isSpeakingHere) && <AnimatedDetailAction key="speak" actionId="speak" reduceMotion={reduceMotion}>
                <StandaloneActionButton
                  className={isSpeakingHere ? 'icon-button speech-active' : 'icon-button'}
                  label={isSpeakingHere ? t('stopSpeaking') : activeSpeakTooltip}
                  pressed={isSpeakingHere}
                  onClick={toggleSpeech}
                >
                  {isSpeakingHere ? <Square className="speech-stop-icon" aria-hidden="true" /> : <Volume2 aria-hidden="true" />}
                </StandaloneActionButton>
              </AnimatedDetailAction>}
            </AnimatePresence>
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
                  onOpenChange={(open) => { if (open) closeShortcuts(true); setPopup(open ? 'detailLanguage' : null); }}
                  selectFocusTarget={input}
                />
              </span>
            )}
            <button
              ref={shortcutsButton}
              type="button"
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
          headerKeys={shortcutsHeaderKeys}
          closing={shortcutsClosing}
          groups={standaloneShortcutGroups}
        />}
        <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
        <ActionTooltipHost />
      </section>
    </div>
    {!capabilities.nativeHistory && state.clipboardVisible && clipboardRightVisible && <HistoryDivider t={t} width={state.clipboardWidth} command={command}
      onStart={() => closePopup(true)} />}
  </div>;
}

function StandaloneActionButton({
  className,
  label,
  pressed,
  onClick,
  children,
}: {
  className: string;
  label: string;
  pressed?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  const present = useIsPresent();
  return <button
    type="button"
    className={className}
    data-tooltip={label}
    data-tooltip-side="top"
    aria-label={label}
    aria-pressed={pressed}
    disabled={!present}
    aria-hidden={!present}
    inert={!present}
    tabIndex={present ? undefined : -1}
    onMouseDown={(event) => event.preventDefault()}
    onClick={present ? onClick : undefined}>
    {children}
  </button>;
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
