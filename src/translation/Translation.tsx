import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { flushSync } from 'react-dom';
import { listen } from '@tauri-apps/api/event';
import type { ViewProps } from '../App';
import { ActivityBeam } from '../shared/ActivityBeam';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { languageName, providerLanguages, supportsLanguage, supportsTranslation, type TranslationEngine as Engine } from '../shared/languages';
import { appleLanguagePackMissing, translationRetryServices } from '../shared/translationServices';
import { inputWithinLimits } from '../shared/input';
import { displaySource, dragSourceSelection, editSource, sourceDragDelta } from '../shared/source';
import { editsText, matchesBinding, type ShortcutAction } from '../shared/shortcuts';
import { translationShortcutEnabled, type TranslationOutput, type TranslationPreferences } from '../shared/contracts';
import { cn } from '../lib/utils';
import { ClipboardDetail } from '../clipboard/ClipboardDetail';
import { RecordsWorkspace } from '../shared/RecordsWorkspace';
import { useClipboardRightKeyBridge } from '../shared/clipboardRightKeys';
import { useRecordsPreviewShortcut } from '../shared/recordPreviewShortcut';
import { HistoryDivider } from './HistoryDivider';
import { HistoryIcon } from './HistoryIcon';
import { useNativeChrome } from './useNativeChrome';

type Popup = 'source' | 'primary' | 'secondary';
type TranslationRequest = { text: string; source: string; targets: string[] };
type PartialTranslation = { id: string; translations: string[]; sourceLanguage: string; errors: (string | null)[] };

const TRANSLATION_STRATEGY_VERSION = 1;
const SOURCE_DRAG_MOVE_THRESHOLD = 3;
let sourceMeasure: CanvasRenderingContext2D | null | undefined;

function sourcePrefixWidth(font: string, prefix: string) {
  sourceMeasure ??= document.createElement('canvas').getContext('2d');
  if (!sourceMeasure) return prefix.length;
  sourceMeasure.font = font;
  return sourceMeasure.measureText(prefix).width;
}

export function Translation({ t, snapshot, command, native, activity }: ViewProps) {
  const [draft, setDraft] = useState('');
  const [source, setSource] = useState(snapshot.translationPreferences.sourceLanguage);
  const [detectedSource, setDetectedSource] = useState<string | null>(null);
  const [primary, setPrimary] = useState(snapshot.translationPreferences.primaryLanguage);
  const [secondary, setSecondary] = useState(snapshot.translationPreferences.secondaryLanguage);
  const [notice, setNotice] = useState<'inputLimit' | null>(null);
  const [serviceError, setServiceError] = useState<string | null>(null);
  const copyOperation = useRef(0);
  const copying = useRef(new Map<number, number>());
  const requestRevision = useRef(0);
  const completedOutput = useRef<TranslationOutput | null>(null);
  const partialTicket = useRef<{ id: string; request: TranslationRequest; pending: boolean } | null>(null);
  const [partial, setPartial] = useState<PartialTranslation | null>(null);
  const [retrying, setRetrying] = useState(false);
  const [failedRequest, setFailedRequest] = useState<{ request: TranslationRequest; engine: Engine; reuseTargetIndex?: number } | null>(null);
  const [partialEngine, setPartialEngine] = useState<Engine | null>(null);
  const [standalonePending, setStandalonePending] = useState(0);
  const activeRunReleases = useRef(new Set<() => void>());
  const pendingLanguageInFlight = useRef<{ source: number; primary: number; secondary: number }>({ source: 0, primary: 0, secondary: 0 });
  const cancellation = useRef<Promise<unknown>>(Promise.resolve());
  const receiveSelection = useRef<(context: { text: string; error: string | null }) => void>(() => {});
  const [popup, setPopup] = useState<Popup | null>(null);
  const [cachedResults, setCachedResults] = useState<string[]>([]);
  const [sourceWidth, setSourceWidth] = useState(140);
  const sourceBar = useRef<HTMLElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const normalizedCaret = useRef<number | null>(null);
  const sourceDrag = useRef({ active: false, moved: false, taken: false, anchor: 0, startPointer: 0, pointer: 0, frame: 0 });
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

  const state = snapshot.window;
  const standaloneVisible = state.standaloneTranslationVisible;
  const standaloneVisibleRef = useRef(standaloneVisible);
  standaloneVisibleRef.current = standaloneVisible;
  const clipboardRightVisible = state.clipboardVisible && state.clipboardDetailVisible;
  const rightVisible = standaloneVisible || clipboardRightVisible;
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

  useEffect(() => {
    ++copyOperation.current; copying.current.clear();
    return () => { ++copyOperation.current; };
  }, [draft, cachedResults, partial?.id, standaloneVisible]);

  const capabilities = snapshot.capabilities;
  const languagesAvailable = supportsTranslation(snapshot.translationEngine, source, [primary, ...(secondary === 'none' ? [] : [secondary])]);
  const shortcutBinding = (action: ShortcutAction) => {
    const preferences = preferencesRef.current;
    return translationShortcutEnabled(preferences, action) ? preferences.shortcuts[action] : null;
  };
  const primaryPressed = (event: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey'>) => capabilities.primaryModifier === 'meta' ? event.metaKey : event.ctrlKey;
  const sourceLabel = `${languageName(source === 'auto' && detectedSource ? detectedSource : source, t)}${supportsLanguage(snapshot.translationEngine, 'source', source) ? '' : ` (${t('languageUnavailable')})`}`;
  const nativeChrome = useNativeChrome(native && capabilities.nativeChrome, standaloneVisible, { sourceLabel, sourceWidth }, () => {
    setPopup((current) => current === 'source' ? null : 'source');
  });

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
    // Always keep selection_ready active so tray Open Translation handoff works on all platforms,
    // while only probing eagerly on mount when native selection capture is supported.
    if (capabilities.selection) {
      void remove.then(take).catch(() => { if (!disposed) setServiceError(t('selectionReadError')); });
    }
    return () => { disposed = true; void remove.then((unlisten) => unlisten()); };
  }, [native, capabilities.selection]);

  useEffect(() => {
    completedOutput.current = null;
    cancelRequest(); setCachedResults([]); setServiceError(null); setDetectedSource(null);
  }, [snapshot.translationEngine]);

  useEffect(() => {
    const wantSecondary = secondary !== 'none';
    if (!standaloneVisible || state.secondaryEnabled === wantSecondary) return;
    void command('translation_columns_set', { secondaryEnabled: wantSecondary });
  }, [secondary, standaloneVisible, state.secondaryEnabled, command]);

  const wasStandaloneVisible = useRef(standaloneVisible);
  useEffect(() => {
    if (wasStandaloneVisible.current && !standaloneVisible) {
      cancelRequest();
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
    if (standaloneVisible) input.current?.focus({ preventScroll: true });
  }, [standaloneVisible, state.standaloneFocus]);

  useEffect(() => {
    if (!standaloneVisible || secondary !== 'none') return;
    const active = document.activeElement;
    if (!active || active === document.body || (active instanceof Element && active.closest('.secondary-off'))) {
      input.current?.focus({ preventScroll: true });
    }
  }, [standaloneVisible, secondary]);

  useLayoutEffect(() => {
    if (normalizedCaret.current === null) return;
    input.current?.setSelectionRange(normalizedCaret.current, normalizedCaret.current);
    normalizedCaret.current = null;
  }, [draft]);

  useEffect(() => { setPopup(null); }, [snapshot.locale, state.clipboardWidth, standaloneVisible]);
  useEffect(() => () => { sourceDrag.current.active = false; cancelAnimationFrame(sourceDrag.current.frame); }, []);
  useEffect(() => {
    const close = () => setPopup(null);
    window.addEventListener('blur', close);
    window.addEventListener('resize', close);
    window.addEventListener('nami:window-moved', close);
    return () => { window.removeEventListener('blur', close); window.removeEventListener('resize', close); window.removeEventListener('nami:window-moved', close); };
  }, []);

  useLayoutEffect(() => {
    const bar = sourceBar.current;
    const picker = bar?.querySelector<HTMLElement>('.language-picker');
    if (!capabilities.nativeHistory || !standaloneVisible || !bar || !picker) return;
    const measure = () => {
      const clamped = picker.offsetWidth > 0 ? Math.min(200, Math.max(32, picker.offsetWidth)) : 0;
      bar.style.paddingRight = `${clamped + 24}px`;
      if (clamped > 0) setSourceWidth(clamped);
    };
    const observer = new ResizeObserver(measure);
    observer.observe(picker);
    void document.fonts.ready.then(measure);
    measure();
    return () => observer.disconnect();
  }, [source, detectedSource, snapshot.locale, standaloneVisible, capabilities.nativeHistory]);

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
    partialTicket.current = null; setPartial(null); setRetrying(false); setFailedRequest(null); setPartialEngine(null);
  }

  function cancelRequest() {
    const hasBackendWork = activeRunReleases.current.size > 0 || partialTicket.current !== null;
    discardRequestView();
    if (native && hasBackendWork) {
      cancellation.current = cancellation.current.then(() => invoke('translation_cancel', { scope: 'standalone' })).catch(() => {});
    }
  }

  async function translateText(text: string, sourceLanguage: string, targetLanguages: string[], reuse?: TranslationOutput, refreshTarget?: number) {
    cancelRequest();
    const preservesDetection = refreshTarget !== undefined && reuse?.text === text && reuse.translation.requestedSource === sourceLanguage;
    const retained = targetLanguages.map((target, index) => index !== refreshTarget && reuse?.text === text
      && reuse.translation.requestedSource === sourceLanguage
      && (reuse.translation.targetEngines?.[index] ?? reuse.translation.engine) === snapshot.translationEngine
      && reuse.translation.strategyVersion === TRANSLATION_STRATEGY_VERSION
      && reuse.targetLanguages[index] === target ? reuse.translations[index] ?? '' : '');
    setPopup(null); setCachedResults(retained); setServiceError(null); setNotice(null);
    if (!preservesDetection) setDetectedSource(null);
    if (snapshot.storageError || !supportsTranslation(snapshot.translationEngine, sourceLanguage, targetLanguages)) return;
    if (!inputWithinLimits(text)) { setNotice('inputLimit'); return; }
    if (!native) { setServiceError(t('openNamiToTranslate')); return; }
    const revision = requestRevision.current;
    await cancellation.current;
    if (requestRevision.current !== revision) return;
    await runTranslation(
      { text, source: sourceLanguage, targets: targetLanguages },
      revision,
      { ...(refreshTarget !== undefined && reuse?.text === text ? { reuseTargetIndex: refreshTarget } : {}) },
    );
  }

  async function runTranslation(request: TranslationRequest, revision: number, options: { retryId?: string; retryEngine?: Engine; reuseTargetIndex?: number }) {
    const engine = options.retryEngine ?? (options.retryId ? partialEngine : null) ?? snapshot.translationEngine;
    let counted = true;
    const releasePending = () => {
      if (!counted) return;
      counted = false;
      setStandalonePending((count) => Math.max(0, count - 1));
    };
    activeRunReleases.current.add(releasePending);
    setStandalonePending((count) => count + 1);
    try {
      const result = await invoke<TranslationOutput | { partial: PartialTranslation }>('translation_run', { ...request, scope: 'standalone', ...options });
      if (requestRevision.current !== revision) return;
      const output = 'partial' in result ? result.partial : result;
      if ('partial' in result) {
        completedOutput.current = null;
        partialTicket.current = { id: result.partial.id, request, pending: false };
        setPartial(result.partial); setPartialEngine(engine);
      } else {
        completedOutput.current = result;
        partialTicket.current = null;
        setPartial(null);
      }
      setCachedResults(output.translations); setDetectedSource(output.sourceLanguage === 'auto' ? null : output.sourceLanguage);
    } catch (error) {
      if (requestRevision.current === revision && String(error) !== 'cancelled') {
        setServiceError(String(error));
        if (!options.retryId) setFailedRequest({ request, engine, reuseTargetIndex: options.reuseTargetIndex });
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
      retryRequest.targets.filter((_, index) => !partial || !!partial.errors[index]))
    : [];

  function retryTranslation(engine?: Engine) {
    const ticket = partialTicket.current;
    if (retrying || snapshot.storageError) return;
    if (ticket && ticket.id === partial?.id && !ticket.pending) {
      ticket.pending = true;
      setRetrying(true); setServiceError(null);
      input.current?.focus({ preventScroll: true });
      void runTranslation(ticket.request, ++requestRevision.current, { retryId: ticket.id, ...(engine ? { retryEngine: engine } : {}) });
    } else if (failedRequest && engine) {
      setRetrying(true); setServiceError(null); setFailedRequest(null);
      input.current?.focus({ preventScroll: true });
      void runTranslation(failedRequest.request, ++requestRevision.current, {
        retryEngine: engine,
        ...(failedRequest.reuseTargetIndex !== undefined ? { reuseTargetIndex: failedRequest.reuseTargetIndex } : {}),
      });
    }
  }
  const languagePackAction = (error: string | null | undefined) => capabilities.appleTranslation && appleLanguagePackMissing(error) &&
    <button type="button" onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button>;
  const retryAfterDownload = !partial && appleLanguagePackMissing(serviceError) &&
    <button type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation('apple')}>{t('retry')}</button>;
  const retryElsewhere = retryServices.map(({ code, retry }) => <button key={code} type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation(code)}>
    {t(retry)}
  </button>);

  function submit() {
    if (!draft.trim() || composing.current || snapshot.storageError || !languagesAvailable) return;
    void translateText(draft, source, [primary, ...(secondary === 'none' ? [] : [secondary])]);
    input.current?.focus({ preventScroll: true });
  }

  receiveSelection.current = (context) => {
    completedOutput.current = null;
    cancelRequest(); normalizedCaret.current = null;
    const preferred = preferencesRef.current;
    setDraft(context.text); setSource(preferred.sourceLanguage); setDetectedSource(null); setPrimary(preferred.primaryLanguage); setSecondary(preferred.secondaryLanguage); setCachedResults([]); setNotice(null);
    sourceRef.current = preferred.sourceLanguage; primaryRef.current = preferred.primaryLanguage; secondaryRef.current = preferred.secondaryLanguage;
    setServiceError(context.error === 'permission_required' ? t('selectionPermissionRequired') : context.error === 'selection_copy_no_change' ? t('selectionCopyDisabled') : context.error ? t('selectionUnavailable') : null);
    const targets = [preferred.primaryLanguage, ...(preferred.secondaryLanguage === 'none' ? [] : [preferred.secondaryLanguage])];
    if (context.text.trim()) void translateText(context.text, preferred.sourceLanguage, targets);
    input.current?.focus({ preventScroll: true });
  };

  function changeLanguage(side: 'source' | 'primary' | 'secondary', value: string) {
    const current = { source, primary, secondary };
    if (current[side] === value) return;
    const next = { ...current, [side]: value };
    sourceRef.current = next.source; primaryRef.current = next.primary; secondaryRef.current = next.secondary;
    ({ source: setSource, primary: setPrimary, secondary: setSecondary })[side](value);
    pendingLanguageInFlight.current[side] += 1;
    void command('translation_preferences_set', side === 'source' ? { sourceLanguage: value } : side === 'primary' ? { primaryLanguage: value } : { secondaryLanguage: value })
      .finally(() => {
        pendingLanguageInFlight.current[side] = Math.max(0, pendingLanguageInFlight.current[side] - 1);
      });
    if (side === 'source') setDetectedSource(null);
    const targets = [next.primary, ...(next.secondary === 'none' ? [] : [next.secondary])];
    if (draft.trim()) {
      void translateText(draft, next.source, targets, side === 'source' ? undefined : completedOutput.current ?? undefined, side === 'primary' ? 0 : side === 'secondary' ? 1 : undefined);
    } else {
      cancelRequest(); setCachedResults([]); setNotice(null); setServiceError(null);
    }
  }

  function copyTranslation(requestedIndex: number) {
    const index = partial ? requestedIndex : requestedIndex === 1 && cachedResults[1] ? 1 : 0;
    if (!native || !capabilities.clipboardWrite || !cachedResults[index] || copying.current.has(index)) return;
    setPopup(null);
    const operation = ++copyOperation.current;
    copying.current.set(index, operation);
    void invoke('translation_copy', { scope: 'standalone', part: index ? 'secondary' : 'primary' })
      .catch(() => {})
      .finally(() => { if (copying.current.get(index) === operation) copying.current.delete(index); });
  }

  function focusInput() {
    setPopup(null);
    input.current?.focus({ preventScroll: true });
  }

  function clearDraft() {
    setPopup(null);
    completedOutput.current = null;
    cancelRequest();
    setDraft('');
    setCachedResults([]);
    setServiceError(null);
    setNotice(null);
    setDetectedSource(null);
    input.current?.focus({ preventScroll: true });
  }

  function handleStandaloneKeydown(event: globalThis.KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || composing.current || event.keyCode === 229) return;
    if (editsText(event)) return;
    if (event.key === 'Escape' && popup) {
      event.preventDefault(); setPopup(null); input.current?.focus({ preventScroll: true });
    } else if (matchesBinding(shortcutBinding('focusSearch'), event)) {
      event.preventDefault(); if (!event.repeat) focusInput();
    } else if (matchesBinding(shortcutBinding('translate'), event)) {
      event.preventDefault();
      if (!event.repeat) submit();
    } else if (matchesBinding(shortcutBinding('copyPrimary'), event)) {
      event.preventDefault(); copyTranslation(0);
    } else if (matchesBinding(shortcutBinding('copySecondary'), event)) {
      event.preventDefault(); copyTranslation(1);
    } else if (matchesBinding(shortcutBinding('pin'), event)) {
      event.preventDefault(); if (!event.repeat) togglePin();
    } else if (matchesBinding({ code: 'KeyK', modifiers: [capabilities.primaryModifier] }, event)) {
      event.preventDefault(); if (!event.repeat) clearDraft();
    } else if (event.key === 'Escape' || matchesBinding({ code: 'KeyW', modifiers: [capabilities.primaryModifier] }, event)) {
      event.preventDefault(); setPopup(null); void command('window_hide', { region: 'translation' });
    } else if (event.target === input.current && event.key === 'Enter' && !primaryPressed(event)) {
      event.preventDefault();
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
    sourceRef.current = next.source; primaryRef.current = next.primary; secondaryRef.current = next.secondary;
    setSource(next.source); setPrimary(next.primary); setSecondary(next.secondary);
    if (!standaloneVisibleRef.current) {
      completedOutput.current = null;
      cancelRequest();
      setCachedResults([]);
      setServiceError(null);
      setDetectedSource(null);
      return;
    }
    const text = draftRef.current;
    if (!text.trim()) return;
    const targets = [next.primary, ...(next.secondary === 'none' ? [] : [next.secondary])];
    const sourceChanged = next.source !== current.source;
    const primaryChanged = next.primary !== current.primary;
    const secondaryChanged = next.secondary !== current.secondary;
    if (sourceChanged || (primaryChanged && secondaryChanged)) void translateText(text, next.source, targets);
    else if (primaryChanged) void translateText(text, next.source, targets, completedOutput.current ?? undefined, 0);
    else void translateText(text, next.source, targets, completedOutput.current ?? undefined, 1);
  };

  function togglePin() {
    setPopup(null);
    void command('window_pin', { region: 'translation', pinned: !state.translationPinned });
    input.current?.focus({ preventScroll: true });
  }

  function picker(id: Popup, value: string, onChange: (value: string) => void, extra?: 'auto' | 'none') {
    return <SearchableDropdown value={value} onChange={onChange}
      label={t(id === 'source' ? 'sourceLanguage' : id === 'primary' ? 'primaryLanguage' : 'secondaryLanguage')}
      items={[...(extra ? [{ code: extra, name: extra === 'auto' ? t('autoDetect') : t('noneOption') }] : []), ...providerLanguages(snapshot.translationEngine, id === 'source' ? 'source' : 'target')]} t={t}
      valueLabel={id === 'source' ? sourceLabel : value === 'none' || supportsLanguage(snapshot.translationEngine, 'target', value) ? undefined : `${languageName(value, t)} (${t('languageUnavailable')})`}
      description={id === 'source' && source === 'auto' && detectedSource ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}` : undefined} side={id === 'source' ? 'bottom' : 'top'} open={popup === id}
      hiddenTrigger={id === 'source' && nativeChrome}
      onOpenChange={(open) => setPopup(open ? id : null)} />;
  }

  const taskStatus = serviceError ?? (notice ? t(notice) : !languagesAvailable ? t('languageNotSupported') : null);
  const hasResults = !notice && cachedResults.some(Boolean);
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
      <section hidden={!standaloneVisible} className={cn('translation-panel', nativeChrome && 'native-chrome')} data-native-chrome={nativeChrome} data-pinned={state.translationPinned || undefined} data-tauri-drag-region="deep" aria-label={t('translation')} tabIndex={-1}
        onKeyDown={keydown}
        onKeyDownCapture={(event) => {
          if (primaryPressed(event)) { keydown(event); if (event.defaultPrevented) event.stopPropagation(); }
        }}>
        <ActivityBeam label={t('working')} active={standaloneVisible && standalonePending > 0} />
        <div className="drag-strip" data-tauri-drag-region />
        <header ref={sourceBar} className="source-bar" data-detected-language={detectedSource ?? undefined}>
          {state.translationPinned && <button
            type="button"
            className="icon-button translation-pin"
            aria-label={t('unpinTranslation')}
            aria-pressed={true}
            title={t('unpinTranslation')}
            onClick={togglePin}
          ><HistoryIcon name="pin.fill" /></button>}
          <textarea ref={input} className="source-input" aria-label={t('sourceLabel')} rows={1} wrap="off" spellCheck={false} value={displaySource(draft)}
            onChange={(event) => {
              completedOutput.current = null;
              cancelRequest(); setServiceError(null); setDetectedSource(null);
              const next = event.target.value;
              // Like FinderX, leave ordinary typing and IME selection to the editor.
              normalizedCaret.current = displaySource(next) === next ? null : displaySource(next.slice(0, event.target.selectionStart)).length;
              setDraft(editSource(draft, next)); setNotice(null); setCachedResults([]);
            }}
            onCompositionStart={() => { composing.current = true; }} onCompositionEnd={() => { composing.current = false; }}
            onPointerDown={beginSourceDrag} onPointerMove={moveSourceDrag} onPointerUp={(event) => stopSourceDrag(event.currentTarget, event.pointerId)} onPointerCancel={(event) => stopSourceDrag(event.currentTarget, event.pointerId)} onBlur={() => stopSourceDrag()} />
          {picker('source', source, (value) => changeLanguage('source', value), 'auto')}
        </header>
        <div className={cn('result-columns', secondary === 'none' && 'single-column', taskStatus && !hasResults && 'task-status-only')}>
          {[primary, ...(secondary === 'none' ? [] : [secondary])].map((_, index) => <section className="result-column" tabIndex={-1} key={index} data-tauri-drag-region="deep" aria-label={index ? t('secondaryLanguage') : t('primaryLanguage')}>
            {!notice && cachedResults[index] && <span data-tauri-drag-region="false">{cachedResults[index]}</span>}
            {partial?.errors[index] && <div className="result-error" data-tauri-drag-region="false">
              <span role="alert">{partial.errors[index]}</span>
              {languagePackAction(partial.errors[index])}
              <button type="button" disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation()}>{t(retrying ? 'translationRetrying' : 'retry')}</button>
              {retryElsewhere}
            </div>}
          </section>)}
          {taskStatus && !hasResults && <div className="translation-status" data-tauri-drag-region="false"><span role={serviceError ? 'alert' : 'status'}>{taskStatus}</span>{languagePackAction(serviceError)}{retryAfterDownload}{serviceError && retryElsewhere}</div>}
        </div>
        {taskStatus && hasResults && <div className="translation-status with-results" data-tauri-drag-region="false"><span role={serviceError ? 'alert' : 'status'}>{taskStatus}</span>{languagePackAction(serviceError)}{retryAfterDownload}{serviceError && !partial && retryElsewhere}</div>}
        <footer className={cn('translation-footer', secondary === 'none' && 'single-column')}>
          <div className="language-slot">{picker('primary', primary, (value) => changeLanguage('primary', value))}</div>
          <div className={cn('language-slot', secondary === 'none' && 'secondary-off')}>
            {picker('secondary', secondary, (value) => changeLanguage('secondary', value), 'none')}
          </div>
        </footer>
      </section>
    </div>
    {!capabilities.nativeHistory && state.clipboardVisible && clipboardRightVisible && <HistoryDivider t={t} width={state.clipboardWidth} command={command}
      onStart={() => setPopup(null)} />}
  </div>;
}
