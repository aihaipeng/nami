import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ArrowLeftRight, CircleCheck, ClipboardPaste, Globe, Square, Undo2, Volume2 } from 'lucide-react';
import { AnimatePresence, useIsPresent, useReducedMotion } from 'motion/react';
import type { ViewProps } from '../App';
import { ActivityBeam } from '../shared/ActivityBeam';
import { HistoryList } from '../shared/HistoryList';
import { AnimatedDetailAction } from '../shared/RecordActions';
import { SearchableDropdown, ServiceMark } from '../shared/SearchableDropdown';
import type { ClipboardResult } from '../shared/contracts';
import { autoDetectOption, languageName, providerLanguages, supportsLanguage, type TranslationEngine as Engine } from '../shared/languages';
import { appleLanguagePackMissing, availableTranslationServices, localizeTranslationError, translationRetryServices, translationServices } from '../shared/translationServices';
import { useActionDone } from '../shared/useActionDone';
import { isSpeakableLanguage, useSpeechPlayback } from '../shared/useSpeechPlayback';
import { HistoryIcon } from '../translation/HistoryIcon';
import { countUnicodeScalars } from './previewText';
import type { ClipboardTranslationSession, TranslationTab } from './translationSession';

export function ClipboardDetailTranslate({
  t,
  snapshot,
  command,
  native,
  active,
  recordId,
  busy,
  session,
  onExitTranslate,
}: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & {
  active: boolean;
  recordId: string | null;
  busy: boolean;
  session: ClipboardTranslationSession;
  onExitTranslate: () => Promise<boolean> | void;
}) {
  const state = snapshot.window;
  const capabilities = snapshot.capabilities;
  const entry = session.entry;
  const [popup, setPopup] = useState<'language' | 'engine' | null>(null);
  const [supportedSpeechLanguages, setSupportedSpeechLanguages] = useState<string[]>([]);
  const copyPasteRevision = useRef(0);
  const previousContext = useRef<{ recordId: string | null; tab: TranslationTab; recordsSession: number | undefined } | null>(null);
  const resultList = useRef<HTMLDivElement>(null);
  const resultPinned = useRef<HTMLDivElement>(null);
  const reduceMotion = useReducedMotion();
  const { speechState, voiceRefreshSeq, stopSpeech, speak } = useSpeechPlayback({
    native,
    enabled: capabilities.speech,
    active,
  });

  const draft = entry?.draft ?? '';
  const activeTab: TranslationTab = entry?.activeTab ?? 'primary';
  const source = entry?.source ?? snapshot.translationPreferences.sourceLanguage;
  const detectedSource = entry?.detectedSource ?? null;
  const primary = entry?.primary ?? snapshot.translationPreferences.primaryLanguage;
  const secondary = entry?.secondary ?? snapshot.translationPreferences.secondaryLanguage;
  const cachedResults = entry?.cachedResults ?? [];
  const completedOutput = entry?.completedOutput ?? null;
  const partial = entry?.partial ?? null;
  const partialEngine = entry?.partialEngine ?? null;
  const partialTicket = entry?.partialTicket ?? null;
  const failedRequest = entry?.failedRequest ?? null;
  const retrying = entry?.retrying ?? false;
  const translating = entry?.translating ?? false;
  const notice = entry?.notice ?? null;
  const serviceError = entry?.serviceError ?? null;
  const sessionEngine = entry?.sessionEngine ?? null;

  const currentTab: TranslationTab = activeTab;
  const { doneKey, run } = useActionDone(`${recordId ?? ''}:${currentTab}`);
  const effectiveEngine: Engine = sessionEngine ?? snapshot.translationEngine;
  const sourceSupported = supportsLanguage(effectiveEngine, 'source', source);
  const primarySupported = supportsLanguage(effectiveEngine, 'target', primary);
  const secondarySupported = supportsLanguage(effectiveEngine, 'target', secondary);
  const activeTabSupported = currentTab === 'source'
    ? sourceSupported
    : currentTab === 'secondary'
      ? sourceSupported && secondarySupported
      : sourceSupported && primarySupported;
  const sourceLabel = `${languageName(source === 'auto' && detectedSource ? detectedSource : source, t)}${supportsLanguage(effectiveEngine, 'source', source) ? '' : ` (${t('languageUnavailable')})`}`;
  const primaryLabel = `${languageName(primary, t)}${supportsLanguage(effectiveEngine, 'target', primary) ? '' : ` (${t('languageUnavailable')})`}`;
  const secondaryLabel = `${languageName(secondary, t)}${supportsLanguage(effectiveEngine, 'target', secondary) ? '' : ` (${t('languageUnavailable')})`}`;

  function selectTab(next: TranslationTab) {
    setPopup(null);
    if (next !== currentTab) stopSpeech();
    if (recordId) session.selectTab(recordId, next);
  }

  useEffect(() => {
    ++copyPasteRevision.current;
    resultList.current?.scrollTo(0, 0);
    const previous = previousContext.current;
    previousContext.current = { recordId, tab: currentTab, recordsSession: state.recordsSession };
    if (previous && (previous.recordId !== recordId || previous.tab !== currentTab || previous.recordsSession !== state.recordsSession)) {
      stopSpeech();
    }
  }, [currentTab, recordId, state.recordsSession, stopSpeech]);

  useEffect(() => () => {
    ++copyPasteRevision.current;
  }, []);

  const resolvedSourceLanguage = source === 'auto' ? detectedSource : source;
  const speechCandidatesKey = [...new Set(
    [resolvedSourceLanguage, primary, secondary].filter(isSpeakableLanguage),
  )].join(',');

  const consumedVoiceRefreshSeq = useRef(voiceRefreshSeq);
  useEffect(() => {
    const forceRefresh = consumedVoiceRefreshSeq.current !== voiceRefreshSeq;
    if (forceRefresh) consumedVoiceRefreshSeq.current = voiceRefreshSeq;
    if (!native || !capabilities.speech || !active) {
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
  }, [native, capabilities.speech, active, speechCandidatesKey, voiceRefreshSeq]);

  useEffect(() => { setPopup(null); }, [snapshot.locale, active, currentTab, recordId, session.popupResetSeq]);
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

  const currentRetryEngine = partialEngine ?? failedRequest?.engine;
  const retryRequest = partial ? partialTicket?.request : failedRequest?.request;
  const retryServices = currentRetryEngine && retryRequest
    ? translationRetryServices(capabilities.appleTranslation, currentRetryEngine, retryRequest.source,
      retryRequest.targets.filter((_, index) => {
        if (!partial) return true;
        const slotIndex = partialTicket?.mapping?.slotIndices[index] ?? index;
        return Boolean(partial.errors[slotIndex]);
      }))
    : [];

  const languagePackAction = (error: string | null | undefined) => capabilities.appleTranslation && appleLanguagePackMissing(error) &&
    <button type="button" onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button>;
  const retryCurrent = !partial && failedRequest &&
    <button type="button" disabled={retrying || !!snapshot.storageError} onClick={() => { stopSpeech(); if (recordId) session.retryTranslation(recordId, failedRequest.engine); }}>{t(retrying ? 'translationRetrying' : 'retry')}</button>;
  const retryElsewhere = retryServices.map(({ code, retry }) => <button key={code} type="button" disabled={retrying || !!snapshot.storageError} onClick={() => { stopSpeech(); if (recordId) session.retryTranslation(recordId, code); }}>
    {t(retry)}
  </button>);

  const activePickerLabel = t(currentTab === 'source' ? 'sourceLanguage' : currentTab === 'primary' ? 'primaryLanguage' : 'secondaryLanguage');
  const activePickerTooltip = t(currentTab === 'source' ? 'switchSourceLanguage' : currentTab === 'primary' ? 'switchPrimaryLanguage' : 'switchSecondaryLanguage');
  const activeCopyTooltip = t(currentTab === 'source' ? 'copyTranslateSource' : currentTab === 'primary' ? 'copyTranslatePrimary' : 'copyTranslateSecondary');
  const activePasteTooltip = t(currentTab === 'source' ? 'pasteTranslateSource' : currentTab === 'primary' ? 'pasteTranslatePrimary' : 'pasteTranslateSecondary');
  const activeSpeakTooltip = t(currentTab === 'source' ? 'speakTranslateSource' : currentTab === 'primary' ? 'speakTranslatePrimary' : 'speakTranslateSecondary');
  const activePickerValue = currentTab === 'source' ? source : currentTab === 'primary' ? primary : secondary;
  const activePickerValueLabel = currentTab === 'source' ? sourceLabel : currentTab === 'primary' ? primaryLabel : secondaryLabel;
  const activePickerItems = [
    ...(currentTab === 'source' ? [autoDetectOption(t)] : []),
    ...providerLanguages(effectiveEngine, currentTab === 'source' ? 'source' : 'target', t),
  ];
  const activePickerDescription = currentTab === 'source' && source === 'auto' && detectedSource
    ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}`
    : undefined;

  const activeIndex = currentTab === 'secondary' ? 1 : 0;
  const activeResult = currentTab === 'source' ? '' : (notice ? '' : cachedResults[activeIndex] ?? '');
  const activePartialError = currentTab === 'source' ? null : partial?.errors[activeIndex] ?? null;
  const activeServiceError = currentTab === 'source' || partial !== null || !activeTabSupported
    || (failedRequest?.reuseTargetIndex !== undefined && failedRequest.reuseTargetIndex !== activeIndex)
    || (failedRequest?.mapping !== undefined && !failedRequest.mapping.slotIndices.includes(activeIndex))
    ? null
    : serviceError;
  const displayedPartialError = localizeTranslationError(activePartialError, t);
  const displayedServiceError = localizeTranslationError(activeServiceError, t);
  const taskStatus = displayedServiceError ?? (notice ? t(notice) : !activeTabSupported ? t('languageNotSupported') : null);
  const activeColumnPending = currentTab !== 'source' && !activeResult && !activePartialError && !taskStatus && (translating || retrying);
  const activeColumnBusy = currentTab === 'source'
    ? (translating || retrying) && completedOutput === null && partial === null
    : !activeResult.trim() && (translating || retrying);
  const activeEngine: Engine = (currentTab !== 'source'
    ? (completedOutput?.translation.targetEngines?.[activeIndex] ?? completedOutput?.translation.engine ?? partialEngine ?? failedRequest?.engine)
    : (completedOutput?.translation.engine ?? partialEngine ?? failedRequest?.engine)) ?? effectiveEngine;
  const serviceMeta = translationServices[activeEngine];
  const engineItems = availableTranslationServices(capabilities.appleTranslation);
  const displayedText = currentTab === 'source' ? draft : activeResult;
  const characterCount = useMemo(() => countUnicodeScalars(displayedText), [displayedText]);
  const sourceDisplayLabel = source === 'auto'
    ? (detectedSource ? `${t('autoDetect')} · ${languageName(detectedSource, t)}` : t('autoDetect'))
    : sourceLabel;
  const activeMetaRoleLabel = t(currentTab === 'source' ? 'translateMetaSource' : 'translateMetaTarget');
  const activeMetaLanguageLabel = currentTab === 'source'
    ? sourceDisplayLabel
    : currentTab === 'secondary'
      ? secondaryLabel
      : primaryLabel;
  const canCopy = native && Boolean(displayedText.trim()) && capabilities.clipboardWrite;
  const canPaste = native && Boolean(displayedText.trim()) && capabilities.autoPaste && capabilities.clipboardWrite;
  const contentActionsReady = !busy && !notice && !activeColumnBusy && (
    currentTab === 'source'
      ? Boolean(draft.trim())
      : Boolean(activeResult.trim()) && !activePartialError
  );
  const showCopy = contentActionsReady && canCopy;
  const showPaste = contentActionsReady && canPaste;
  const activeSpeechLanguage = currentTab === 'source'
    ? resolvedSourceLanguage
    : currentTab === 'secondary'
      ? secondary
      : primary;
  const hasFinishedTranslation = !busy && !notice && !activeColumnBusy && (
    currentTab === 'source'
      ? Boolean(draft.trim()) && (completedOutput !== null || partial !== null)
      : Boolean(activeResult.trim()) && !activePartialError
  );
  const canSpeak = native
    && capabilities.speech
    && hasFinishedTranslation
    && isSpeakableLanguage(activeSpeechLanguage)
    && supportedSpeechLanguages.includes(activeSpeechLanguage);
  const isSpeakingHere = speechState.speaking
    && speechState.scope === 'clipboard'
    && speechState.recordId === recordId
    && speechState.tab === currentTab;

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
      scope: 'clipboard',
      recordId,
      tab: currentTab,
    });
  }

  async function copyCurrentText(): Promise<boolean> {
    if (!canCopy) return false;
    const revision = copyPasteRevision.current;
    const text = displayedText;
    try {
      await invoke(
        'clipboard_text_copy',
        currentTab === 'source' && recordId ? { text, sourceRecordId: recordId } : { text },
      );
      return copyPasteRevision.current === revision;
    } catch {
      return false;
    }
  }

  async function pasteCurrentText(): Promise<boolean> {
    if (!canPaste) return false;
    const revision = copyPasteRevision.current;
    const text = displayedText;
    try {
      const result = await invoke<ClipboardResult>(
        'clipboard_text_paste',
        recordId ? { text, sourceRecordId: recordId } : { text },
      );
      return copyPasteRevision.current === revision && result.status === 'dispatched';
    } catch {
      return false;
    }
  }

  return <>
    <ActivityBeam label={t('working')} active={active && (translating || busy)} />
    <header className="clipboard-detail-toolbar" data-tauri-drag-region>
      <div key={recordId ?? ''} className="clipboard-detail-mode clipboard-translate-tabs" role="group" aria-label={t('translateViewTabs')} data-tauri-drag-region="false">
        <button key="primary" type="button" data-tab="primary" aria-pressed={currentTab === 'primary'} aria-description={primaryLabel} onClick={() => selectTab('primary')}>{t('translateTabPrimary')}</button>
        <button key="secondary" type="button" data-tab="secondary" aria-pressed={currentTab === 'secondary'} aria-description={secondaryLabel} onClick={() => selectTab('secondary')}>{t('translateTabSecondary')}</button>
        <button key="source" type="button" data-tab="source" aria-pressed={currentTab === 'source'} aria-description={sourceDisplayLabel} onClick={() => selectTab('source')}>{t('translateTabSource')}</button>
      </div>
      <div className="history-row-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false">
        <AnimatePresence key={recordId ?? ''} initial={false}>
          {showCopy && <AnimatedDetailAction key="copy" actionId="copy" reduceMotion={reduceMotion}>
            <TranslateContentActionButton
              className={doneKey === 'copy' ? 'icon-button record-copied' : 'icon-button'}
              label={activeCopyTooltip}
              onClick={() => { void run('copy', copyCurrentText, { lockWhileDone: true }); }}>
              {doneKey === 'copy' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <HistoryIcon name="doc.on.doc" />}
            </TranslateContentActionButton>
          </AnimatedDetailAction>}
          {showPaste && <AnimatedDetailAction key="paste" actionId="paste" reduceMotion={reduceMotion}>
            <TranslateContentActionButton
              className={doneKey === 'paste' ? 'icon-button record-copied' : 'icon-button'}
              label={activePasteTooltip}
              onClick={() => { void run('paste', pasteCurrentText, { lockWhileDone: true }); }}>
              {doneKey === 'paste' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <ClipboardPaste aria-hidden="true" />}
            </TranslateContentActionButton>
          </AnimatedDetailAction>}
          {(canSpeak || isSpeakingHere) && <AnimatedDetailAction key="speak" actionId="speak" reduceMotion={reduceMotion}>
            <TranslateContentActionButton
              className={isSpeakingHere ? 'icon-button speech-active' : 'icon-button'}
              label={isSpeakingHere ? t('stopSpeaking') : activeSpeakTooltip}
              pressed={isSpeakingHere}
              onClick={() => { toggleSpeech(); }}>
              {isSpeakingHere ? <Square className="speech-stop-icon" aria-hidden="true" /> : <Volume2 aria-hidden="true" />}
            </TranslateContentActionButton>
          </AnimatedDetailAction>}
        </AnimatePresence>
        <span className="history-action" data-action="translate">
          <button type="button"
            className="icon-button"
            aria-label={t('back')}
            disabled={!native || busy}
            onClick={() => { stopSpeech(); void onExitTranslate(); }}>
            <Undo2 aria-hidden="true" />
          </button>
        </span>
        <span className="history-action" data-action="language">
          <SearchableDropdown
            value={activePickerValue}
            onChange={(value) => { stopSpeech(); if (recordId) session.changeLanguage(recordId, currentTab, value); }}
            label={activePickerLabel}
            items={activePickerItems}
            t={t}
            valueLabel={activePickerValueLabel}
            description={activePickerDescription}
            triggerTitle={activePickerTooltip}
            iconTrigger={<Globe aria-hidden="true" />}
            side="bottom"
            align="end"
            swallowOutside
            showTooltip={false}
            open={popup === 'language'}
            onOpenChange={(open) => setPopup(open ? 'language' : null)}
          />
        </span>
        <span className="history-action" data-action="engine">
          <SearchableDropdown
            value={activeEngine}
            onChange={(value) => {
              setPopup(null);
              stopSpeech();
              if (recordId) session.selectEngine(recordId, value as Engine);
            }}
            label={t('settingsService')}
            items={engineItems}
            t={t}
            searchable={false}
            menuWidth={216}
            triggerTitle={t('switchTranslationEngine')}
            iconTrigger={<ArrowLeftRight aria-hidden="true" />}
            side="bottom"
            align="end"
            swallowOutside
            showTooltip={false}
            open={popup === 'engine'}
            onOpenChange={(open) => setPopup(open ? 'engine' : null)}
          />
        </span>
      </div>
    </header>
    <HistoryList scrollOnly active={active} scrollLabel={currentTab === 'source' ? t('scrollSourceAria') : t('scrollTranslationAria')} list={resultList} pinnedList={resultPinned} pinned={[]} onNearEnd={() => {}}>
      {currentTab === 'source'
        ? <div className="clipboard-translate-result" role="region" aria-label={t('sourceLabel')}>
          {draft && <div className="clipboard-detail-text">{draft}</div>}
        </div>
        : <div className="clipboard-translate-result" role="region" aria-busy={activeColumnPending || undefined} aria-label={currentTab === 'secondary' ? t('secondaryLanguage') : t('primaryLanguage')}>
          {activeResult && <div className="clipboard-detail-text">{activeResult}</div>}
          {activeColumnPending && <div className="translation-detail-skeleton" aria-hidden="true"><span /><span /><span /></div>}
          {activePartialError && <div className="result-error">
            <span role="alert">{displayedPartialError}</span>
            <div className="translation-error-actions">
              {languagePackAction(activePartialError)}
              <button type="button" disabled={retrying || !!snapshot.storageError} onClick={() => { stopSpeech(); if (recordId) session.retryTranslation(recordId); }}>{t(retrying ? 'translationRetrying' : 'retry')}</button>
              {retryElsewhere}
            </div>
          </div>}
          {taskStatus && !activeResult && !activePartialError && <div className="translation-status">
            <span role={activeServiceError ? 'alert' : 'status'}>{taskStatus}</span>
            {activeServiceError && (languagePackAction(activeServiceError) || retryCurrent || retryElsewhere.length > 0) && (
              <div className="translation-error-actions">
                {languagePackAction(activeServiceError)}{retryCurrent}{retryElsewhere}
              </div>
            )}
          </div>}
          {taskStatus && activeResult && !activePartialError && <div className="translation-status with-results">
            <span role={activeServiceError ? 'alert' : 'status'}>{taskStatus}</span>
            {activeServiceError && (languagePackAction(activeServiceError) || retryCurrent || (!partial && retryElsewhere.length > 0)) && (
              <div className="translation-error-actions">
                {languagePackAction(activeServiceError)}{retryCurrent}{!partial && retryElsewhere}
              </div>
            )}
          </div>}
        </div>}
    </HistoryList>
    <footer className="clipboard-detail-metadata">
      <div><span>{activeMetaRoleLabel}</span><span title={activeMetaLanguageLabel}>{activeMetaLanguageLabel}</span></div>
      <div data-meta="characters"><span>{t('translateMetaCharacters')}</span><span>{characterCount.toLocaleString('en')}</span></div>
      <div>
        <span>{t('translateMetaService')}</span>
        <span className="history-row-heading">
          {serviceMeta.icon && <ServiceMark icon={serviceMeta.icon} monochrome={'monochrome' in serviceMeta} className="history-origin" />}
          <span className="history-languages" title={serviceMeta.name}>{serviceMeta.name}</span>
        </span>
      </div>
    </footer>
  </>;
}

function TranslateContentActionButton({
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
    aria-label={label}
    aria-pressed={pressed}
    disabled={!present}
    aria-hidden={!present}
    inert={!present}
    tabIndex={present ? undefined : -1}
    onClick={present ? onClick : undefined}>
    {children}
  </button>;
}
