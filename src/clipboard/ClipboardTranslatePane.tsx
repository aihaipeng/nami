import { useEffect, useEffectEvent, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ArrowLeftRight, Globe } from 'lucide-react';
import type { ViewProps } from '../App';
import { ActivityBeam } from '../shared/ActivityBeam';
import { ActionTooltipHost } from '../shared/ActionTooltip';
import { HistoryList } from '../shared/HistoryList';
import { restorePanelFocus } from '../shared/FloatingPanel';
import { SearchableDropdown, ServiceMark } from '../shared/SearchableDropdown';
import type { TranslationOutput, TranslationPreferences } from '../shared/contracts';
import { inputWithinLimits } from '../shared/input';
import { languageName, providerLanguages, supportsLanguage, supportsTranslation, type TranslationEngine as Engine } from '../shared/languages';
import { matchesBinding } from '../shared/shortcuts';
import { appleLanguagePackMissing, availableTranslationServices, translationRetryServices, translationServices } from '../shared/translationServices';

type Tab = 'source' | 'primary' | 'secondary';
type TranslationRequest = { text: string; source: string; targets: string[] };
type PartialTranslation = { id: string; translations: string[]; sourceLanguage: string; errors: (string | null)[] };
type ClipboardTranslationContext = { recordId: string; text: string; error: string | null };

type TranslationMapping = { totalTargets: number; targetLanguages: string[]; slotIndices: number[] };

const TRANSLATION_STRATEGY_VERSION = 1;

export function ClipboardTranslatePane({ t, snapshot, command, native }: ViewProps) {
  const state = snapshot.window;
  const active = state.clipboardVisible && state.clipboardTranslationVisible;
  const capabilities = snapshot.capabilities;
  const [draft, setDraft] = useState('');
  const [activeTab, setActiveTab] = useState<Tab>('primary');
  const [source, setSource] = useState(snapshot.translationPreferences.sourceLanguage);
  const [detectedSource, setDetectedSource] = useState<string | null>(null);
  const [primary, setPrimary] = useState(snapshot.translationPreferences.primaryLanguage);
  const [secondary, setSecondary] = useState(snapshot.translationPreferences.secondaryLanguage);
  const [cachedResults, setCachedResults] = useState<string[]>([]);
  const [partial, setPartial] = useState<PartialTranslation | null>(null);
  const [partialEngine, setPartialEngine] = useState<Engine | null>(null);
  const [failedRequest, setFailedRequest] = useState<{ request: TranslationRequest; engine: Engine; reuseTargetIndex?: number; mapping?: TranslationMapping } | null>(null);
  const [retrying, setRetrying] = useState(false);
  const [translating, setTranslating] = useState(false);
  const [notice, setNotice] = useState<'inputLimit' | null>(null);
  const [serviceError, setServiceError] = useState<string | null>(null);
  const [popup, setPopup] = useState<'language' | 'engine' | null>(null);
  const [sessionEngine, setSessionEngine] = useState<Engine | null>(null);

  const paneRef = useRef<HTMLElement>(null);

  const requestRevision = useRef(0);
  const completedOutput = useRef<TranslationOutput | null>(null);
  const partialTicket = useRef<{ id: string; request: TranslationRequest; pending: boolean } | null>(null);
  const cancellation = useRef<Promise<unknown>>(Promise.resolve());
  const resultList = useRef<HTMLDivElement>(null);
  const resultPinned = useRef<HTMLDivElement>(null);
  const sourceRef = useRef(source);
  const primaryRef = useRef(primary);
  const secondaryRef = useRef(secondary);
  const draftRef = useRef(draft);
  const sessionEngineRef = useRef<Engine | null>(sessionEngine);
  const previousGlobalEngine = useRef<Engine>(snapshot.translationEngine);
  const preferencesRef = useRef(snapshot.translationPreferences);
  const lastBroadcast = useRef(snapshot.translationPreferences);
  const receiveContext = useRef<(context: ClipboardTranslationContext) => void>(() => {});
  const applyPreferences = useRef<(preferences: TranslationPreferences) => void>(() => {});
  sourceRef.current = source;
  primaryRef.current = primary;
  secondaryRef.current = secondary;
  draftRef.current = draft;
  sessionEngineRef.current = sessionEngine;
  preferencesRef.current = snapshot.translationPreferences;

  const currentTab: Tab = secondary === 'none' && activeTab === 'secondary' ? 'primary' : activeTab;
  const effectiveEngine: Engine = sessionEngine ?? snapshot.translationEngine;
  const sourceSupported = supportsLanguage(effectiveEngine, 'source', source);
  const primarySupported = supportsLanguage(effectiveEngine, 'target', primary);
  const secondarySupported = secondary === 'none' || supportsLanguage(effectiveEngine, 'target', secondary);
  const activeTabSupported = currentTab === 'source'
    ? sourceSupported
    : currentTab === 'secondary'
      ? sourceSupported && secondarySupported
      : sourceSupported && primarySupported;
  const sourceLabel = `${languageName(source === 'auto' && detectedSource ? detectedSource : source, t)}${supportsLanguage(effectiveEngine, 'source', source) ? '' : ` (${t('languageUnavailable')})`}`;
  const primaryLabel = `${languageName(primary, t)}${supportsLanguage(effectiveEngine, 'target', primary) ? '' : ` (${t('languageUnavailable')})`}`;
  const secondaryLabel = `${languageName(secondary, t)}${secondary === 'none' || supportsLanguage(effectiveEngine, 'target', secondary) ? '' : ` (${t('languageUnavailable')})`}`;

  function selectTab(next: Tab) {
    setPopup(null);
    setActiveTab(next);
  }

  function discardRequestView() {
    ++requestRevision.current;
    partialTicket.current = null;
    setPartial(null);
    setRetrying(false);
    setTranslating(false);
    setFailedRequest(null);
    setPartialEngine(null);
  }

  function cancelRequest() {
    discardRequestView();
    if (native) cancellation.current = cancellation.current.then(() => invoke('translation_cancel', { scope: 'clipboard' })).catch(() => {});
  }

  function resetPane() {
    completedOutput.current = null;
    cancelRequest();
    sessionEngineRef.current = null;
    setSessionEngine(null);
    setDraft('');
    setActiveTab('primary');
    setCachedResults([]);
    setDetectedSource(null);
    setNotice(null);
    setServiceError(null);
    setPopup(null);
  }

  useEffect(() => () => {
    ++requestRevision.current;
    if (native) void invoke('translation_cancel', { scope: 'clipboard' }).catch(() => {});
  }, [native]);

  useEffect(() => {
    resultList.current?.scrollTo(0, 0);
  }, [currentTab, state.clipboardTranslationRecordId, state.recordsSession]);

  useEffect(() => {
    if (!active) resetPane();
  }, [active, state.recordsSession]);

  useEffect(() => {
    if (previousGlobalEngine.current === snapshot.translationEngine) return;
    previousGlobalEngine.current = snapshot.translationEngine;
    completedOutput.current = null;
    sessionEngineRef.current = null;
    setSessionEngine(null);
    setServiceError(null);
    setDetectedSource(null);
    const text = draftRef.current;
    if (active && text.trim()) {
      const targets = [primaryRef.current, ...(secondaryRef.current === 'none' ? [] : [secondaryRef.current])];
      void translateText(text, sourceRef.current, targets, undefined, undefined, snapshot.translationEngine);
    } else {
      cancelRequest();
      setCachedResults([]);
    }
  }, [snapshot.translationEngine]);

  useEffect(() => { setPopup(null); }, [snapshot.locale, active, currentTab]);
  useEffect(() => {
    const close = () => setPopup(null);
    window.addEventListener('blur', close);
    window.addEventListener('resize', close);
    window.addEventListener('nami:window-moved', close);
    return () => {
      window.removeEventListener('blur', close);
      window.removeEventListener('resize', close);
      window.removeEventListener('nami:window-moved', close);
    };
  }, []);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const remove = listen<TranslationPreferences>('translation_preferences_changed', ({ payload }) => {
      if (!disposed) applyPreferences.current(payload);
    });
    return () => { disposed = true; void remove.then((unlisten) => unlisten()).catch(() => {}); };
  }, [native]);

  useEffect(() => {
    if (!native || !active) return;
    let disposed = false;
    const take = async () => {
      const context = await invoke<ClipboardTranslationContext | null>('clipboard_translation_take');
      if (!disposed && context) receiveContext.current(context);
    };
    const remove = listen('clipboard_translation_ready', () => {
      void take().catch(() => { if (!disposed) setServiceError(t('clipboardReadError')); });
    });
    void remove.then(take).catch(() => { if (!disposed) setServiceError(t('clipboardReadError')); });
    return () => { disposed = true; void remove.then((unlisten) => unlisten()).catch(() => {}); };
  }, [native, active]);

  async function translateText(text: string, sourceLanguage: string, targetLanguages: string[], reuse?: TranslationOutput, refreshTarget?: number, engineOverride?: Engine) {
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
    setServiceError(null);
    setNotice(null);
    if (!preservesDetection) setDetectedSource(null);
    const supportedIndices = supportsLanguage(targetEngine, 'source', sourceLanguage)
      ? targetLanguages.map((target, index) => supportsLanguage(targetEngine, 'target', target) ? index : -1).filter((index) => index >= 0)
      : [];
    if (snapshot.storageError || supportedIndices.length === 0) return;
    if (!inputWithinLimits(text)) { setNotice('inputLimit'); return; }
    if (!native) { setServiceError(t('openNamiToTranslate')); return; }
    const revision = requestRevision.current;
    await cancellation.current;
    if (requestRevision.current !== revision) return;
    const requestTargets = supportedIndices.map((index) => targetLanguages[index]);
    const fullTargets = supportedIndices.length === targetLanguages.length;
    await runTranslation(
      { text, source: sourceLanguage, targets: requestTargets },
      revision,
      {
        ...(fullTargets && refreshTarget !== undefined && reuse?.text === text ? { reuseTargetIndex: refreshTarget } : {}),
        ...(targetEngine !== snapshot.translationEngine ? { retryEngine: targetEngine } : {}),
      },
      fullTargets ? undefined : { totalTargets: targetLanguages.length, targetLanguages, slotIndices: supportedIndices },
    );
  }

  async function runTranslation(
    request: TranslationRequest,
    revision: number,
    options: { retryId?: string; retryEngine?: Engine; reuseTargetIndex?: number },
    mapping?: TranslationMapping,
  ) {
    const engine = options.retryEngine ?? (options.retryId ? partialEngine : null) ?? sessionEngineRef.current ?? snapshot.translationEngine;
    setTranslating(true);
    try {
      const result = await invoke<TranslationOutput | { partial: PartialTranslation }>('translation_run', { ...request, scope: 'clipboard', ...options });
      if (requestRevision.current !== revision) return;
      const output = 'partial' in result ? result.partial : result;
      const expand = <T,>(values: T[], fallback: T) => {
        if (!mapping) return values;
        const expanded = Array.from({ length: mapping.totalTargets }, () => fallback);
        mapping.slotIndices.forEach((slot, index) => {
          if (index < values.length) expanded[slot] = values[index];
        });
        return expanded;
      };
      const translations = expand(output.translations, '');
      if ('partial' in result) {
        completedOutput.current = null;
        partialTicket.current = { id: result.partial.id, request, pending: false };
        setPartial(mapping ? { ...result.partial, translations, errors: expand(result.partial.errors, null) } : result.partial);
        setPartialEngine(engine);
      } else {
        completedOutput.current = mapping
          ? { ...result, targetLanguages: mapping.targetLanguages, translations }
          : result;
        partialTicket.current = null;
        setPartial(null);
      }
      setCachedResults(translations);
      setDetectedSource(output.sourceLanguage === 'auto' ? null : output.sourceLanguage);
    } catch (error) {
      if (requestRevision.current === revision && String(error) !== 'cancelled') {
        setServiceError(String(error));
        if (!options.retryId) setFailedRequest({ request, engine, reuseTargetIndex: options.reuseTargetIndex, mapping });
      }
    } finally {
      if (requestRevision.current === revision) {
        if (options.retryId || options.retryEngine) {
          if (partialTicket.current) partialTicket.current.pending = false;
          setRetrying(false);
        }
        setTranslating(false);
      }
    }
  }

  receiveContext.current = (context) => {
    completedOutput.current = null;
    cancelRequest();
    const preferred = preferencesRef.current;
    sessionEngineRef.current = null;
    setSessionEngine(null);
    setDraft(context.text);
    setActiveTab('primary');
    setSource(preferred.sourceLanguage);
    setDetectedSource(null);
    setPrimary(preferred.primaryLanguage);
    setSecondary(preferred.secondaryLanguage);
    setCachedResults([]);
    setNotice(null);
    sourceRef.current = preferred.sourceLanguage;
    primaryRef.current = preferred.primaryLanguage;
    secondaryRef.current = preferred.secondaryLanguage;
    setServiceError(context.error ? context.error : null);
    const targets = [preferred.primaryLanguage, ...(preferred.secondaryLanguage === 'none' ? [] : [preferred.secondaryLanguage])];
    if (context.text.trim()) void translateText(context.text, preferred.sourceLanguage, targets, undefined, undefined, snapshot.translationEngine);
  };

  applyPreferences.current = (preferences) => {
    const previous = lastBroadcast.current;
    lastBroadcast.current = preferences;
    const current = { source: sourceRef.current, primary: primaryRef.current, secondary: secondaryRef.current };
    const next = {
      source: preferences.sourceLanguage === previous.sourceLanguage ? current.source : preferences.sourceLanguage,
      primary: preferences.primaryLanguage === previous.primaryLanguage ? current.primary : preferences.primaryLanguage,
      secondary: preferences.secondaryLanguage === previous.secondaryLanguage ? current.secondary : preferences.secondaryLanguage,
    };
    if (next.source === current.source && next.primary === current.primary && next.secondary === current.secondary) return;
    sourceRef.current = next.source;
    primaryRef.current = next.primary;
    secondaryRef.current = next.secondary;
    setSource(next.source);
    setPrimary(next.primary);
    setSecondary(next.secondary);
    if (next.secondary === 'none') setActiveTab((tab) => tab === 'secondary' ? 'primary' : tab);
    const text = draftRef.current;
    if (!active || !text.trim()) return;
    const targets = [next.primary, ...(next.secondary === 'none' ? [] : [next.secondary])];
    const sourceChanged = next.source !== current.source;
    const primaryChanged = next.primary !== current.primary;
    const secondaryChanged = next.secondary !== current.secondary;
    if (sourceChanged || (primaryChanged && secondaryChanged)) void translateText(text, next.source, targets);
    else if (primaryChanged) void translateText(text, next.source, targets, completedOutput.current ?? undefined, 0);
    else void translateText(text, next.source, targets, completedOutput.current ?? undefined, 1);
  };

  function changeLanguage(side: 'source' | 'primary' | 'secondary', value: string) {
    const current = { source, primary, secondary };
    if (current[side] === value) return;
    const next = { ...current, [side]: value };
    sourceRef.current = next.source;
    primaryRef.current = next.primary;
    secondaryRef.current = next.secondary;
    ({ source: setSource, primary: setPrimary, secondary: setSecondary })[side](value);
    if (side === 'secondary' && value === 'none') setActiveTab((tab) => tab === 'secondary' ? 'primary' : tab);
    const persistSide = side === 'source' ? 'source' : 'target';
    if (value === 'auto' || value === 'none' || supportsLanguage(snapshot.translationEngine, persistSide, value)) {
      void command('translation_preferences_set', side === 'source' ? { sourceLanguage: value } : side === 'primary' ? { primaryLanguage: value } : { secondaryLanguage: value });
    }
    if (side === 'source') setDetectedSource(null);
    const targets = [next.primary, ...(next.secondary === 'none' ? [] : [next.secondary])];
    if (draft.trim()) {
      void translateText(draft, next.source, targets, side === 'source' ? undefined : completedOutput.current ?? undefined, side === 'primary' ? 0 : side === 'secondary' ? 1 : undefined);
    } else {
      cancelRequest();
      setCachedResults([]);
      setNotice(null);
      setServiceError(null);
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
      setRetrying(true);
      setServiceError(null);
      void runTranslation(ticket.request, ++requestRevision.current, { retryId: ticket.id, ...(engine ? { retryEngine: engine } : {}) });
    } else if (failedRequest) {
      const targetEngine = engine ?? failedRequest.engine;
      const savedMapping = failedRequest.mapping;
      if (engine && engine !== sessionEngineRef.current) {
        sessionEngineRef.current = engine;
        setSessionEngine(engine);
      }
      if (engine && engine !== failedRequest.engine && draftRef.current.trim()) {
        const fullTargets = [primaryRef.current, ...(secondaryRef.current === 'none' ? [] : [secondaryRef.current])];
        const nextSource = supportsLanguage(targetEngine, 'source', sourceRef.current) ? sourceRef.current : 'auto';
        const nextSupportedTargets = fullTargets.filter((target) => supportsLanguage(targetEngine, 'target', target));
        const targetsChanged = savedMapping !== undefined
          || nextSource !== failedRequest.request.source
          || nextSupportedTargets.length !== failedRequest.request.targets.length
          || nextSupportedTargets.some((target, index) => target !== failedRequest.request.targets[index]);
        if (targetsChanged) {
          if (nextSource !== sourceRef.current) {
            sourceRef.current = nextSource;
            setSource(nextSource);
          }
          void translateText(draftRef.current, nextSource, fullTargets, undefined, undefined, targetEngine);
          return;
        }
      }
      setRetrying(true);
      setServiceError(null);
      setFailedRequest(null);
      void runTranslation(
        failedRequest.request,
        ++requestRevision.current,
        {
          retryEngine: targetEngine,
          ...(failedRequest.reuseTargetIndex !== undefined ? { reuseTargetIndex: failedRequest.reuseTargetIndex } : {}),
        },
        savedMapping,
      );
    }
  }

  const languagePackAction = (error: string | null | undefined) => capabilities.appleTranslation && appleLanguagePackMissing(error) &&
    <button type="button" data-tooltip={t('openTranslationLanguages')} onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button>;
  const retryCurrent = !partial && failedRequest &&
    <button type="button" data-tooltip={t(retrying ? 'translationRetrying' : 'retry')} disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation(failedRequest.engine)}>{t(retrying ? 'translationRetrying' : 'retry')}</button>;
  const retryElsewhere = retryServices.map(({ code, retry }) => <button key={code} type="button" data-tooltip={t(retry)} disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation(code)}>
    {t(retry)}
  </button>);

  const onWindowEscape = useEffectEvent((event: KeyboardEvent) => {
    if (!active || snapshot.window.recordsEditorOpen || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
    if (!matchesBinding({ code: 'Escape', modifiers: [] }, event)) return;
    if (document.querySelector('.clipboard-editor-layer, .clipboard-delete-confirm, .history-shortcuts-panel, .clipboard-context-menu')) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.repeat) return;
    if (popup) {
      setPopup(null);
      restorePanelFocus(paneRef.current?.querySelector<HTMLButtonElement>('button[aria-haspopup=dialog][aria-expanded=true]') ?? null);
    } else {
      void command('clipboard_translation_close', { returnFocus: true });
    }
  });
  useEffect(() => {
    if (!active) return;
    const handle = (event: KeyboardEvent) => onWindowEscape(event);
    window.addEventListener('keydown', handle, true);
    return () => window.removeEventListener('keydown', handle, true);
  }, [active]);

  function selectEngine(nextEngine: Engine) {
    setPopup(null);
    if (nextEngine === activeEngine && !serviceError && !partial) return;
    completedOutput.current = null;
    sessionEngineRef.current = nextEngine;
    setSessionEngine(nextEngine);
    const nextSource = supportsLanguage(nextEngine, 'source', source) ? source : 'auto';
    if (nextSource !== source) {
      sourceRef.current = nextSource;
      setSource(nextSource);
    }
    const targets = [primary, ...(secondary === 'none' ? [] : [secondary])];
    if (draft.trim()) {
      void translateText(draft, nextSource, targets, undefined, undefined, nextEngine);
    } else {
      cancelRequest();
      setCachedResults([]);
      setNotice(null);
      setServiceError(null);
    }
  }

  const activePickerLabel = t(currentTab === 'source' ? 'sourceLanguage' : currentTab === 'primary' ? 'primaryLanguage' : 'secondaryLanguage');
  const activePickerTooltip = t(currentTab === 'source' ? 'switchSourceLanguage' : currentTab === 'primary' ? 'switchPrimaryLanguage' : 'switchSecondaryLanguage');
  const activePickerValue = currentTab === 'source' ? source : currentTab === 'primary' ? primary : secondary;
  const activePickerValueLabel = currentTab === 'source' ? sourceLabel : currentTab === 'primary' ? primaryLabel : secondaryLabel;
  const activePickerItems = [
    ...(currentTab === 'source' ? [{ code: 'auto', name: t('autoDetect') }] : currentTab === 'secondary' ? [{ code: 'none', name: t('noneOption') }] : []),
    ...providerLanguages(effectiveEngine, currentTab === 'source' ? 'source' : 'target'),
  ];
  const activePickerDescription = currentTab === 'source' && source === 'auto' && detectedSource
    ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}`
    : undefined;

  const activeIndex = currentTab === 'secondary' ? 1 : 0;
  const activeResult = currentTab === 'source' ? '' : (notice ? '' : cachedResults[activeIndex] ?? '');
  const activePartialError = currentTab === 'source' ? null : partial?.errors[activeIndex] ?? null;
  const taskStatus = serviceError ?? (notice ? t(notice) : !activeTabSupported ? t('languageNotSupported') : null);
  const activeEngine: Engine = (currentTab !== 'source'
    ? (completedOutput.current?.translation.targetEngines?.[activeIndex] ?? completedOutput.current?.translation.engine ?? partialEngine ?? failedRequest?.engine)
    : (completedOutput.current?.translation.engine ?? partialEngine ?? failedRequest?.engine)) ?? effectiveEngine;
  const serviceMeta = translationServices[activeEngine];
  const engineItems = availableTranslationServices(capabilities.appleTranslation);
  const displayedText = currentTab === 'source' ? draft : activeResult;
  const characterCount = Array.from(displayedText).length;
  const sourceDisplayLabel = source === 'auto'
    ? (detectedSource ? `${t('autoDetect')} · ${languageName(detectedSource, t)}` : t('autoDetect'))
    : sourceLabel;
  const activeMetaRoleLabel = t(currentTab === 'source' ? 'translateTabSource' : currentTab === 'secondary' ? 'translateTabSecondary' : 'translateTabPrimary');
  const activeMetaLanguageLabel = currentTab === 'source'
    ? sourceDisplayLabel
    : currentTab === 'secondary'
      ? secondaryLabel
      : primaryLabel;
  const sourceTabTooltip = `${t('translateTabSource')} · ${sourceDisplayLabel}`;
  const primaryTabTooltip = `${t('translateTabPrimary')} · ${primaryLabel}`;
  const secondaryTabTooltip = `${t('translateTabSecondary')} · ${secondaryLabel}`;

  return <section ref={paneRef} inert={Boolean(snapshot.window.recordsEditorOpen)} className="history-panel clipboard-translate-pane" aria-label={t('translatePane')} aria-busy={translating} tabIndex={-1} onMouseDownCapture={(event) => {
    const target = event.target;
    if (target instanceof Element
      && target.closest('button:not([aria-haspopup=dialog])')
      && !target.closest('[role=dialog], [role=menu]')) {
      event.preventDefault();
      if (paneRef.current && document.activeElement !== paneRef.current) {
        paneRef.current.focus({ preventScroll: true });
      }
    }
  }}>
    <ActivityBeam label={t('working')} active={active && translating} />
    <header className="clipboard-detail-toolbar" data-tauri-drag-region>
      <div className="clipboard-detail-mode clipboard-translate-tabs" role="group" aria-label={t('translateViewTabs')} data-tauri-drag-region="false">
        <button type="button" data-tab="source" aria-pressed={currentTab === 'source'} data-tooltip={sourceTabTooltip} data-tooltip-side="bottom" onClick={() => selectTab('source')}>{t('translateTabSource')}</button>
        <button type="button" data-tab="primary" aria-pressed={currentTab === 'primary'} data-tooltip={primaryTabTooltip} data-tooltip-side="bottom" onClick={() => selectTab('primary')}>{t('translateTabPrimary')}</button>
        {secondary !== 'none' && <button type="button" data-tab="secondary" aria-pressed={currentTab === 'secondary'} data-tooltip={secondaryTabTooltip} data-tooltip-side="bottom" onClick={() => selectTab('secondary')}>{t('translateTabSecondary')}</button>}
      </div>
      <div className="history-row-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false">
        <span className="history-action" data-action="language">
          <SearchableDropdown
            value={activePickerValue}
            onChange={(value) => changeLanguage(currentTab, value)}
            label={activePickerLabel}
            items={activePickerItems}
            t={t}
            valueLabel={activePickerValueLabel}
            description={activePickerDescription}
            triggerTitle={activePickerTooltip}
            iconTrigger={<Globe aria-hidden="true" />}
            side="bottom"
            open={popup === 'language'}
            onOpenChange={(open) => setPopup(open ? 'language' : null)}
          />
        </span>
        <span className="history-action" data-action="engine">
          <SearchableDropdown
            value={activeEngine}
            onChange={(value) => selectEngine(value as Engine)}
            label={t('settingsService')}
            items={engineItems}
            t={t}
            searchable={false}
            menuWidth={232}
            triggerTitle={t('switchTranslationEngine')}
            iconTrigger={<ArrowLeftRight aria-hidden="true" />}
            side="bottom"
            open={popup === 'engine'}
            onOpenChange={(open) => setPopup(open ? 'engine' : null)}
          />
        </span>
      </div>
    </header>
    <div className="clipboard-translate-body" data-tauri-drag-region="false">
      <HistoryList scrollOnly active={active} list={resultList} pinnedList={resultPinned} pinned={[]} onNearEnd={() => {}}>
        {currentTab === 'source'
          ? <div className="clipboard-translate-result" role="region" aria-label={t('sourceLabel')}>
            {draft && <div className="clipboard-detail-text">{draft}</div>}
          </div>
          : <div className="clipboard-translate-result" role="region" aria-label={currentTab === 'secondary' ? t('secondaryLanguage') : t('primaryLanguage')}>
            {activeResult && <div className="clipboard-detail-text">{activeResult}</div>}
            {activePartialError && <div className="result-error">
              <span role="alert">{activePartialError}</span>
              {languagePackAction(activePartialError)}
              <button type="button" data-tooltip={t(retrying ? 'translationRetrying' : 'retry')} disabled={retrying || !!snapshot.storageError} onClick={() => retryTranslation()}>{t(retrying ? 'translationRetrying' : 'retry')}</button>
              {retryElsewhere}
            </div>}
            {taskStatus && !activeResult && !activePartialError && <div className="translation-status">
              <span role={serviceError ? 'alert' : 'status'}>{taskStatus}</span>
              {languagePackAction(serviceError)}{retryCurrent}{serviceError && retryElsewhere}
            </div>}
            {taskStatus && activeResult && <div className="translation-status with-results">
              <span role={serviceError ? 'alert' : 'status'}>{taskStatus}</span>
              {languagePackAction(serviceError)}{retryCurrent}{serviceError && !partial && retryElsewhere}
            </div>}
          </div>}
      </HistoryList>
    </div>
    <footer className="clipboard-detail-metadata">
      <div><span>{t('translateMetaCharacters')}</span><span>{characterCount.toLocaleString('en')}</span></div>
      <div><span>{activeMetaRoleLabel}</span><span title={activeMetaLanguageLabel}>{activeMetaLanguageLabel}</span></div>
      <div>
        <span>{t('translateMetaService')}</span>
        <span className="history-row-heading">
          {serviceMeta.icon && <ServiceMark icon={serviceMeta.icon} monochrome={'monochrome' in serviceMeta} className="history-origin" />}
          <span className="history-languages" title={serviceMeta.name}>{serviceMeta.name}</span>
        </span>
      </div>
    </footer>
    <ActionTooltipHost />
  </section>;
}
