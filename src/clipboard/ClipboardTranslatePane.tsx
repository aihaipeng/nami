import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ArrowLeftRight, CircleCheck, ClipboardPaste, Globe, Square, Undo2, Volume2 } from 'lucide-react';
import type { ViewProps } from '../App';
import { ActivityBeam } from '../shared/ActivityBeam';
import { HistoryList } from '../shared/HistoryList';
import { SearchableDropdown, ServiceMark } from '../shared/SearchableDropdown';
import type { ClipboardResult, SpeechState } from '../shared/contracts';
import { languageName, providerLanguages, supportsLanguage, type TranslationEngine as Engine } from '../shared/languages';
import { appleLanguagePackMissing, availableTranslationServices, translationRetryServices, translationServices } from '../shared/translationServices';
import { useActionDone } from '../shared/useActionDone';
import { HistoryIcon } from '../translation/HistoryIcon';
import type { ClipboardTranslationSession, TranslationTab } from './translationSession';

const IDLE_SPEECH: SpeechState = { speaking: false, scope: null, recordId: null, tab: null };

function isSpeakableLanguage(code: string | null | undefined): code is string {
  if (!code) return false;
  const trimmed = code.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  return lower !== 'auto' && lower !== 'mul' && lower !== 'und' && lower !== 'none';
}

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
  const [speechState, setSpeechState] = useState<SpeechState>(IDLE_SPEECH);
  const [supportedSpeechLanguages, setSupportedSpeechLanguages] = useState<string[]>([]);
  const [voiceRefreshSeq, setVoiceRefreshSeq] = useState(0);
  const copyPasteRevision = useRef(0);
  const speechGeneration = useRef(0);
  const speechPending = useRef(false);
  const speakingRef = useRef(false);
  const previousContext = useRef<{ recordId: string | null; tab: TranslationTab; recordsSession: number | undefined } | null>(null);
  const resultList = useRef<HTMLDivElement>(null);
  const resultPinned = useRef<HTMLDivElement>(null);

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

  const currentTab: TranslationTab = secondary === 'none' && activeTab === 'secondary' ? 'primary' : activeTab;
  const { doneKey, run } = useActionDone(`${recordId ?? ''}:${currentTab}`);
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

  speakingRef.current = speechState.speaking || speechPending.current;

  function stopSpeech() {
    ++speechGeneration.current;
    speechPending.current = false;
    setSpeechState(IDLE_SPEECH);
    if (native && capabilities.speech && speakingRef.current) {
      speakingRef.current = false;
      void invoke('speech_stop').catch(() => {});
    }
  }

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
  }, [currentTab, recordId, state.recordsSession]);

  useEffect(() => {
    if (!active) stopSpeech();
  }, [active]);

  useEffect(() => () => {
    ++copyPasteRevision.current;
    ++speechGeneration.current;
    if (native && capabilities.speech && speakingRef.current) {
      speakingRef.current = false;
      void invoke('speech_stop').catch(() => {});
    }
  }, [native, capabilities.speech]);

  useEffect(() => {
    if (!native || !capabilities.speech || !active) return;
    let disposed = false;
    const remove = listen<SpeechState>('speech_state_changed', ({ payload }) => {
      if (disposed) return;
      if (!payload.speaking) speechPending.current = false;
      setSpeechState(payload);
    });
    const refreshVoices = () => setVoiceRefreshSeq((seq) => seq + 1);
    window.addEventListener('focus', refreshVoices);
    return () => {
      disposed = true;
      window.removeEventListener('focus', refreshVoices);
      void remove.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native, capabilities.speech, active]);

  const resolvedSourceLanguage = source === 'auto' ? detectedSource : source;
  const speechCandidatesKey = [...new Set(
    [resolvedSourceLanguage, primary, secondary === 'none' ? null : secondary].filter(isSpeakableLanguage),
  )].join(',');

  useEffect(() => {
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
    void invoke<string[]>('speech_supported_languages', { languages })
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
      retryRequest.targets.filter((_, index) => !partial || !!partial.errors[index]))
    : [];

  const languagePackAction = (error: string | null | undefined) => capabilities.appleTranslation && appleLanguagePackMissing(error) &&
    <button type="button" data-tooltip={t('openTranslationLanguages')} onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button>;
  const retryCurrent = !partial && failedRequest &&
    <button type="button" data-tooltip={t(retrying ? 'translationRetrying' : 'retry')} disabled={retrying || !!snapshot.storageError} onClick={() => { stopSpeech(); if (recordId) session.retryTranslation(recordId, failedRequest.engine); }}>{t(retrying ? 'translationRetrying' : 'retry')}</button>;
  const retryElsewhere = retryServices.map(({ code, retry }) => <button key={code} type="button" data-tooltip={t(retry)} disabled={retrying || !!snapshot.storageError} onClick={() => { stopSpeech(); if (recordId) session.retryTranslation(recordId, code); }}>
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
    ? (completedOutput?.translation.targetEngines?.[activeIndex] ?? completedOutput?.translation.engine ?? partialEngine ?? failedRequest?.engine)
    : (completedOutput?.translation.engine ?? partialEngine ?? failedRequest?.engine)) ?? effectiveEngine;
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
  const canCopy = native && Boolean(displayedText.trim()) && capabilities.clipboardWrite;
  const canPaste = native && Boolean(displayedText.trim()) && capabilities.autoPaste && capabilities.clipboardWrite;
  const activeSpeechLanguage = currentTab === 'source'
    ? resolvedSourceLanguage
    : currentTab === 'secondary'
      ? secondary
      : primary;
  const hasFinishedTranslation = !translating && !retrying && !busy && !notice && (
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

  async function toggleSpeech() {
    if (!native || !capabilities.speech) return;
    if (isSpeakingHere) {
      stopSpeech();
      return;
    }
    if (!canSpeak || !isSpeakableLanguage(activeSpeechLanguage) || speechPending.current) return;
    const generation = ++speechGeneration.current;
    speechPending.current = true;
    speakingRef.current = true;
    try {
      const next = await invoke<SpeechState>('speech_speak', {
        text: displayedText,
        language: activeSpeechLanguage,
        scope: 'clipboard',
        recordId,
        tab: currentTab,
      });
      if (speechGeneration.current === generation) {
        speechPending.current = false;
        setSpeechState(next);
      }
    } catch {
      if (speechGeneration.current === generation) {
        speechPending.current = false;
        speakingRef.current = false;
        setSpeechState(IDLE_SPEECH);
      }
    }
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
      <div className="clipboard-detail-mode clipboard-translate-tabs" role="group" aria-label={t('translateViewTabs')} data-tauri-drag-region="false">
        <button type="button" data-tab="source" aria-pressed={currentTab === 'source'} data-tooltip={sourceTabTooltip} data-tooltip-side="bottom" onClick={() => selectTab('source')}>{t('translateTabSource')}</button>
        <button type="button" data-tab="primary" aria-pressed={currentTab === 'primary'} data-tooltip={primaryTabTooltip} data-tooltip-side="bottom" onClick={() => selectTab('primary')}>{t('translateTabPrimary')}</button>
        {secondary !== 'none' && <button type="button" data-tab="secondary" aria-pressed={currentTab === 'secondary'} data-tooltip={secondaryTabTooltip} data-tooltip-side="bottom" onClick={() => selectTab('secondary')}>{t('translateTabSecondary')}</button>}
      </div>
      <div className="history-row-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false">
        <span className="history-action" data-action="translate">
          <button type="button"
            className="icon-button"
            data-tooltip={t('back')} data-tooltip-side="bottom" aria-label={t('back')}
            disabled={!native || busy}
            onClick={() => { stopSpeech(); void onExitTranslate(); }}>
            <Undo2 aria-hidden="true" />
          </button>
        </span>
        <span className="history-action" data-action="copy">
          <button type="button" className={doneKey === 'copy' ? 'icon-button record-copied' : 'icon-button'}
            data-tooltip={activeCopyTooltip} data-tooltip-side="bottom" aria-label={activeCopyTooltip}
            disabled={!canCopy}
            onClick={() => { void run('copy', copyCurrentText, { lockWhileDone: true }); }}>
            {doneKey === 'copy' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <HistoryIcon name="doc.on.doc" />}
          </button>
        </span>
        <span className="history-action" data-action="paste">
          <button type="button" className={doneKey === 'paste' ? 'icon-button record-copied' : 'icon-button'}
            data-tooltip={activePasteTooltip} data-tooltip-side="bottom" aria-label={activePasteTooltip}
            disabled={!canPaste}
            onClick={() => { void run('paste', pasteCurrentText, { lockWhileDone: true }); }}>
            {doneKey === 'paste' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <ClipboardPaste aria-hidden="true" />}
          </button>
        </span>
        {canSpeak && <span className="history-action" data-action="speak">
          <button type="button" className={isSpeakingHere ? 'icon-button speech-active' : 'icon-button'}
            data-tooltip={isSpeakingHere ? t('stopSpeaking') : activeSpeakTooltip}
            data-tooltip-side="bottom"
            aria-label={isSpeakingHere ? t('stopSpeaking') : activeSpeakTooltip}
            aria-pressed={isSpeakingHere}
            onClick={() => { void toggleSpeech(); }}>
            {isSpeakingHere ? <Square className="speech-stop-icon" aria-hidden="true" /> : <Volume2 aria-hidden="true" />}
          </button>
        </span>}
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
            <button type="button" data-tooltip={t(retrying ? 'translationRetrying' : 'retry')} disabled={retrying || !!snapshot.storageError} onClick={() => { if (recordId) session.retryTranslation(recordId); }}>{t(retrying ? 'translationRetrying' : 'retry')}</button>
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
  </>;
}
