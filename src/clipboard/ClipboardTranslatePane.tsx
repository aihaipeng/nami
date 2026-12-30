import { useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type MutableRefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ArrowLeftRight, CircleCheck, ClipboardPaste, Globe, Undo2 } from 'lucide-react';
import type { ViewProps } from '../App';
import { ActivityBeam } from '../shared/ActivityBeam';
import { CLIPBOARD_BLOCKING_OVERLAY_SELECTOR, CLIPBOARD_DETAIL_ACTION_EVENT } from '../shared/clipboardRightKeys';
import { isDetailPageScrollBound } from '../shared/clipboardShortcuts';
import { HistoryList } from '../shared/HistoryList';
import { handleTablistKeyDown } from '../shared/tablist';
import { SearchableDropdown, ServiceMark } from '../shared/SearchableDropdown';
import type { ClipboardResult } from '../shared/contracts';
import { autoDetectOption, languageName, type TranslationEngine as Engine } from '../shared/languages';
import { appleLanguagePackMissing, availableTranslationServices, localizeTranslationError, providerLanguagesWithFallback, supportsLanguageWithFallback, translationRecoveryServices, translationServices } from '../shared/translationServices';
import { createTargetSlot } from '../shared/translationCache';
import { useActionDone } from '../shared/useActionDone';
import { useMeasuredSlidingThumb } from '../shared/useSegmentedGlide';
import { HistoryIcon } from '../translation/HistoryIcon';
import { dispatchLocalClipboardFeedback, resolvePasteFeedbackKind, type ClipboardFeedbackKind } from './clipboardFeedback';
import { countUnicodeScalars } from './previewText';
import { useClipboardTranslationSession, type ClipboardTranslationSession, type TranslationTab } from './translationSession';

const TRANSLATE_TABS: readonly TranslationTab[] = ['primary', 'secondary', 'source'];

export function ClipboardDetailTranslate({
  t,
  snapshot,
  command,
  native,
  active,
  renderTranslate = active,
  recordId,
  busy,
  session,
  onExitTranslate,
}: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & {
  active: boolean;
  renderTranslate?: boolean;
  recordId: string | null;
  busy: boolean;
  session: ClipboardTranslationSession;
  onExitTranslate: () => Promise<boolean> | void;
}) {
  const capabilities = snapshot.capabilities;
  const entry = session.entry;
  const copyPasteRevision = useRef(0);
  const tablistRef = useRef<HTMLDivElement>(null);
  const resultList = useRef<HTMLDivElement>(null);
  const resultPinned = useRef<HTMLDivElement>(null);

  const draft = entry?.draft ?? '';
  const activeTab: TranslationTab = entry?.activeTab ?? 'primary';
  const source = entry?.source ?? snapshot.translationPreferences.sourceLanguage;
  const detectedSource = entry?.detectedSource ?? null;
  const primary = entry?.primary ?? snapshot.translationPreferences.primaryLanguage;
  const secondary = entry?.secondary ?? snapshot.translationPreferences.secondaryLanguage;
  const sourceEngine: Engine = entry?.sourceEngine ?? snapshot.translationEngine;
  const sourceManualLocked = entry?.sourceManualLocked ?? false;
  const primarySlot = entry?.slots[0] ?? createTargetSlot(primary, snapshot.translationEngine);
  const secondarySlot = entry?.slots[1] ?? createTargetSlot(secondary, snapshot.translationEngine);
  const retryingSlots = entry?.retryingSlots ?? [false, false];
  const notice = entry?.notice ?? null;
  const contextServiceError = entry?.serviceError ?? null;

  const currentTab: TranslationTab = activeTab;
  const popupResetKey = `${snapshot.locale}:${active}:${currentTab}:${recordId ?? ''}:${session.popupResetSeq}`;
  const [popupState, setPopupState] = useState<{ key: string; kind: 'language' | 'engine' | null }>({
    key: popupResetKey,
    kind: null,
  });
  const popup = popupState.key === popupResetKey ? popupState.kind : null;
  const setPopup = (kind: 'language' | 'engine' | null) => {
    setPopupState({ key: popupResetKey, kind });
  };
  const { doneKey, announcement, run } = useActionDone(`${recordId ?? ''}:${currentTab}`);
  const autoFallback = snapshot.translationPreferences.autoFallback ?? true;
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
  const sourceLabel = `${languageName(source === 'auto' && detectedSource ? detectedSource : source, t)}${sourceSupported ? '' : ` (${t('languageUnavailable')})`}`;
  const primaryLabel = `${languageName(primary, t)}${primarySupported ? '' : ` (${t('languageUnavailable')})`}`;
  const secondaryLabel = `${languageName(secondary, t)}${secondarySupported ? '' : ` (${t('languageUnavailable')})`}`;

  function selectTab(next: TranslationTab) {
    setPopup(null);
    if (recordId) session.selectTab(recordId, next);
  }

  useEffect(() => {
    ++copyPasteRevision.current;
    resultList.current?.scrollTo(0, 0);
  }, [currentTab, recordId]);

  useEffect(() => () => {
    ++copyPasteRevision.current;
  }, []);

  useEffect(() => {
    const close = () => setPopupState((current) => (current.kind === null ? current : { key: current.key, kind: null }));
    window.addEventListener('blur', close);
    window.addEventListener('resize', close);
    window.addEventListener('nami:window-moved', close);
    return () => {
      window.removeEventListener('blur', close);
      window.removeEventListener('resize', close);
      window.removeEventListener('nami:window-moved', close);
    };
  }, []);

  const activeSlotIndex: 0 | 1 = currentTab === 'secondary' ? 1 : 0;
  const activeSlot = activeSlotIndex === 0 ? primarySlot : secondarySlot;
  const activeSlotAllowFallback = activeSlotIndex === 0 ? primaryAllowFallback : secondaryAllowFallback;
  const activeSlotRetrying = retryingSlots[activeSlotIndex];
  const anyTranslating = primarySlot.pending || secondarySlot.pending;
  const anyRetrying = retryingSlots[0] || retryingSlots[1];
  const activeSlotUnsupported: 'source' | 'target' | null = currentTab === 'source'
    ? null
    : activeSlot.unsupportedReason
      ?? (activeSlotIndex === 0
        ? (!primarySourceSupported ? 'source' : !primarySupported ? 'target' : null)
        : (!secondarySourceSupported ? 'source' : !secondarySupported ? 'target' : null));
  const activeSlotError = currentTab === 'source' || activeSlotRetrying
    ? null
    : (activeSlot.error ?? contextServiceError);
  const sourceContextError = currentTab === 'source' && !draft.trim() && !anyRetrying
    ? contextServiceError
    : null;
  const activeRecoveryEngine = activeSlot.lastFailedEngine ?? activeSlot.requestedEngine;
  const isContextOnlyError = !activeSlot.error && Boolean(contextServiceError);
  const retryServices = currentTab !== 'source' && !isContextOnlyError
    ? translationRecoveryServices({
      allowFallback: activeSlotUnsupported ? false : activeSlotAllowFallback,
      appleAvailable: capabilities.appleTranslation,
      currentEngine: activeRecoveryEngine,
      source,
      targets: [activeSlotIndex === 0 ? primary : secondary],
    })
    : [];

  const languagePackAction = (error: string | null | undefined) => !activeSlotAllowFallback && capabilities.appleTranslation && appleLanguagePackMissing(error) &&
    <button type="button" onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button>;
  const focusActiveTabOnRetry = () => {
    tablistRef.current?.querySelector<HTMLButtonElement>('[role="tab"][aria-selected="true"]')?.focus({ preventScroll: true });
  };
  const showCurrentRetry = Boolean(activeSlot.error || (contextServiceError && native));
  const retryCurrent = showCurrentRetry &&
    <button type="button" disabled={!!snapshot.storageError} onClick={() => {
      if (!recordId) return;
      focusActiveTabOnRetry();
      session.retryTranslation(recordId, undefined, activeSlotIndex);
    }}>{t('retry')}</button>;
  const retryElsewhere = retryServices.map(({ code, retry }) => <button key={code} type="button" disabled={activeSlotRetrying || !!snapshot.storageError} onClick={() => {
    if (!recordId) return;
    focusActiveTabOnRetry();
    session.retryTranslation(recordId, code, activeSlotIndex);
  }}>
    {t(retry)}
  </button>);

  const activePickerLabel = t(currentTab === 'source' ? 'sourceLanguage' : currentTab === 'primary' ? 'primaryLanguage' : 'secondaryLanguage');
  const activePickerTooltip = t(currentTab === 'source' ? 'switchSourceLanguage' : currentTab === 'primary' ? 'switchPrimaryLanguage' : 'switchSecondaryLanguage');
  const activeCopyTooltip = t(currentTab === 'source' ? 'copyTranslateSource' : currentTab === 'primary' ? 'copyTranslatePrimary' : 'copyTranslateSecondary');
  const activePasteTooltip = t(currentTab === 'source' ? 'pasteTranslateSource' : currentTab === 'primary' ? 'pasteTranslatePrimary' : 'pasteTranslateSecondary');
  const activePickerValue = currentTab === 'source' ? source : currentTab === 'primary' ? primary : secondary;
  const activePickerValueLabel = currentTab === 'source' ? sourceLabel : currentTab === 'primary' ? primaryLabel : secondaryLabel;
  const activeEngine: Engine = currentTab === 'primary'
    ? primaryEngineDisplay
    : currentTab === 'secondary'
      ? secondaryEngineDisplay
      : sourceEngine;
  const activePickerAllowFallback = currentTab === 'source'
    ? sourceAllowFallback
    : currentTab === 'primary'
      ? primaryAllowFallback
      : secondaryAllowFallback;
  const activePickerItems = [
    ...(currentTab === 'source' ? [autoDetectOption(t)] : []),
    ...providerLanguagesWithFallback(
      activeEngine,
      currentTab === 'source' ? 'source' : 'target',
      activePickerAllowFallback,
      capabilities.appleTranslation,
      t,
    ),
  ];
  const activePickerDescription = currentTab === 'source' && source === 'auto' && detectedSource
    ? `${t('detectedLanguage')}: ${languageName(detectedSource, t)}`
    : undefined;

  const activeResult = currentTab === 'source' ? '' : (notice ? '' : activeSlot.text);
  const displayedSlotError = localizeTranslationError(activeSlotError, t);
  const displayedSourceContextError = localizeTranslationError(sourceContextError, t);
  const coldLoading = active && Boolean(recordId) && entry === null && !snapshot.storageError;
  const taskStatus = currentTab === 'source'
    ? (notice ? t(notice) : null)
    : displayedSlotError
      ?? (notice ? t(notice) : activeSlotUnsupported === 'source' ? t('sourceLanguageNotSupported') : activeSlotUnsupported === 'target' ? t('languageNotSupported') : null);
  const activeColumnPending = currentTab !== 'source' && !activeResult && !activeSlotError && !taskStatus && (coldLoading || activeSlot.pending || activeSlotRetrying);
  const activeColumnBusy = currentTab === 'source'
    ? coldLoading
    : !activeResult.trim() && (coldLoading || activeSlot.pending || activeSlotRetrying);
  const serviceMeta = translationServices[activeEngine];
  const engineItems = availableTranslationServices(capabilities.appleTranslation);
  const displayedText = currentTab === 'source' ? draft : activeResult;
  const characterCount = useMemo(() => countUnicodeScalars(displayedText), [displayedText]);
  const characterCountText = activeColumnPending
    || Boolean(activeSlotError)
    || Boolean(sourceContextError)
    || Boolean(activeSlotUnsupported)
    || Boolean(notice)
    || !displayedText
    ? '—'
    : characterCount.toLocaleString('en');
  const sourceDisplayLabel = source === 'auto'
    ? (detectedSource ? `${t('autoDetect')} · ${languageName(detectedSource, t)}` : t('autoDetect'))
    : sourceLabel;
  const activeMetaLanguageLabel = currentTab === 'source'
    ? sourceDisplayLabel
    : currentTab === 'secondary'
      ? secondaryLabel
      : primaryLabel;
  const renderCopy = capabilities.clipboardWrite;
  const renderPaste = capabilities.autoPaste && renderCopy;
  const canCopy = native && !snapshot.storageError && Boolean(displayedText.trim()) && renderCopy;
  const canPaste = native && !snapshot.storageError && Boolean(displayedText.trim()) && renderPaste;
  const contentActionsReady = !busy && !notice && !activeColumnBusy && (
    currentTab === 'source'
      ? Boolean(draft.trim())
      : Boolean(activeResult.trim()) && !activeSlotError && !activeSlotUnsupported
  );
  const copyEnabled = contentActionsReady && canCopy;
  const pasteEnabled = contentActionsReady && canPaste;

  function emitTranslateFeedback(kind: ClipboardFeedbackKind) {
    if (!snapshot.capabilities.nativeHistory) {
      dispatchLocalClipboardFeedback(kind);
    } else if (native) {
      void invoke('clipboard_feedback_emit', { kind }).catch(() => {});
    }
  }

  const handleTranslateAction = useEffectEvent((event: Event) => {
    if (!active) return;
    const actionType = (event as CustomEvent<string>).detail;
    if (actionType === 'cycleView') {
      event.preventDefault();
      const index = TRANSLATE_TABS.indexOf(currentTab);
      const nextTab = TRANSLATE_TABS[(index + 1) % TRANSLATE_TABS.length];
      selectTab(nextTab);
      return;
    }
    if (actionType !== 'copy' && actionType !== 'paste' && actionType !== 'derivedCopy' && actionType !== 'derivedPaste') return;
    event.preventDefault();
    if (actionType === 'copy' || actionType === 'derivedCopy') {
      if (copyEnabled) {
        void run('copy', copyCurrentText, { lockWhileDone: true, announcement: t('copiedToClipboard') });
      } else {
        emitTranslateFeedback('copyFailed');
      }
    } else if (pasteEnabled) {
      void run('paste', pasteCurrentText, { lockWhileDone: true, announcement: t('clipboardFeedbackPasted') });
    } else {
      emitTranslateFeedback('pasteFailed');
    }
  });

  useEffect(() => {
    if (!active) return;
    const listener = (event: Event) => handleTranslateAction(event);
    window.addEventListener(CLIPBOARD_DETAIL_ACTION_EVENT, listener);
    return () => window.removeEventListener(CLIPBOARD_DETAIL_ACTION_EVENT, listener);
  }, [active]);

  async function copyCurrentText(): Promise<boolean> {
    if (!canCopy) return false;
    const revision = copyPasteRevision.current;
    const text = displayedText;
    const feedbackKind: ClipboardFeedbackKind = currentTab === 'source' ? 'copiedSource' : 'copiedTranslation';
    try {
      await invoke(
        'clipboard_text_copy',
        currentTab === 'source' && recordId ? { text, sourceRecordId: recordId } : { text },
      );
      emitTranslateFeedback(feedbackKind);
      return copyPasteRevision.current === revision;
    } catch {
      emitTranslateFeedback('copyFailed');
      return false;
    }
  }

  async function pasteCurrentText(): Promise<boolean> {
    if (!canPaste) return false;
    const revision = copyPasteRevision.current;
    const text = displayedText;
    const successFeedbackKind: ClipboardFeedbackKind = currentTab === 'source' ? 'pastedSource' : 'pastedTranslation';
    try {
      const result = await invoke<ClipboardResult>(
        'clipboard_text_paste',
        recordId ? { text, sourceRecordId: recordId } : { text },
      );
      const feedbackKind = resolvePasteFeedbackKind(
        result,
        Boolean(snapshot.window.clipboardPinned),
        successFeedbackKind,
      );
      if (feedbackKind && copyPasteRevision.current === revision) {
        if (snapshot.capabilities.nativeHistory) {
          if (result.status === 'dispatched') emitTranslateFeedback(feedbackKind);
        } else {
          dispatchLocalClipboardFeedback(feedbackKind);
        }
      }
      return copyPasteRevision.current === revision && result.status === 'dispatched';
    } catch {
      if (copyPasteRevision.current === revision) emitTranslateFeedback('pasteFailed');
      return false;
    }
  }

  const dropdownsDisabled = !entry || Boolean(snapshot.storageError);
  const tabThumb = useMeasuredSlidingThumb(
    tablistRef,
    currentTab,
    `${t('translateTabPrimary')}|${t('translateTabSecondary')}|${t('translateTabSource')}`,
    recordId ?? '',
  );

  return <>
    <ActivityBeam label={t('working')} active={active && (coldLoading || anyTranslating || anyRetrying || busy)} delay={0} />
    <header className="clipboard-detail-toolbar" data-tauri-drag-region>
      <div
        key={recordId ?? ''}
        ref={tablistRef}
        className="clipboard-detail-mode clipboard-translate-tabs"
        data-sliding={tabThumb.ready ? 'true' : undefined}
        data-animate={tabThumb.animate ? 'true' : undefined}
        role="tablist"
        aria-label={t('translateViewTabs')}
        aria-orientation="horizontal"
        data-tauri-drag-region="false"
        onKeyDown={(event) => handleTablistKeyDown(event, TRANSLATE_TABS, currentTab, selectTab)}
      >
        {tabThumb.ready && (
          <span
            className="clipboard-detail-mode-thumb"
            aria-hidden="true"
            style={{ transform: `translate3d(${tabThumb.left}px, 0, 0)`, width: `${tabThumb.width}px` }}
          />
        )}
        <button key="primary" type="button" role="tab" data-tab="primary" aria-selected={currentTab === 'primary'} tabIndex={currentTab === 'primary' ? 0 : -1} aria-description={primaryLabel} onClick={() => selectTab('primary')}>{t('translateTabPrimary')}</button>
        <button key="secondary" type="button" role="tab" data-tab="secondary" aria-selected={currentTab === 'secondary'} tabIndex={currentTab === 'secondary' ? 0 : -1} aria-description={secondaryLabel} onClick={() => selectTab('secondary')}>{t('translateTabSecondary')}</button>
        <button key="source" type="button" role="tab" data-tab="source" aria-selected={currentTab === 'source'} tabIndex={currentTab === 'source' ? 0 : -1} aria-description={sourceDisplayLabel} onClick={() => selectTab('source')}>{t('translateTabSource')}</button>
      </div>
      <div className="history-row-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false" onMouseDown={(event) => {
        if ((event.target as HTMLElement).closest('button')) event.preventDefault();
      }}>
        <span className="history-action" data-action="translate">
          <button type="button"
            className="icon-button"
            aria-label={t('back')}
            disabled={!native || busy}
            onClick={() => { void onExitTranslate(); }}>
            <Undo2 aria-hidden="true" />
          </button>
        </span>
        {renderPaste && <span className="history-action" data-action="paste">
          <button
            type="button"
            className={doneKey === 'paste' ? 'icon-button record-copied' : 'icon-button'}
            aria-label={activePasteTooltip}
            disabled={!pasteEnabled}
            onClick={() => { void run('paste', pasteCurrentText, { lockWhileDone: true, announcement: t('clipboardFeedbackPasted') }); }}>
            {doneKey === 'paste' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <ClipboardPaste aria-hidden="true" />}
          </button>
        </span>}
        {renderCopy && <span className="history-action" data-action="copy">
          <button
            type="button"
            className={doneKey === 'copy' ? 'icon-button record-copied' : 'icon-button'}
            aria-label={activeCopyTooltip}
            disabled={!copyEnabled}
            onClick={() => { void run('copy', copyCurrentText, { lockWhileDone: true, announcement: t('copiedToClipboard') }); }}>
            {doneKey === 'copy' ? <CircleCheck className="copy-success" aria-hidden="true" /> : <HistoryIcon name="doc.on.doc" />}
          </button>
        </span>}
        <span className="history-action" data-action="language">
          <SearchableDropdown
            value={activePickerValue}
            onChange={(value) => { if (recordId) session.changeLanguage(recordId, currentTab, value); }}
            label={activePickerLabel}
            items={activePickerItems}
            t={t}
            valueLabel={activePickerValueLabel}
            description={activePickerDescription}
            triggerTitle={activePickerTooltip}
            iconTrigger={<Globe aria-hidden="true" />}
            side="bottom"
            align="end"
            disabled={dropdownsDisabled}
            swallowOutside
            open={popup === 'language'}
            onOpenChange={(open) => setPopup(open ? 'language' : null)}
          />
        </span>
        <span className="history-action" data-action="engine">
          <SearchableDropdown
            value={activeEngine}
            onChange={(value) => {
              setPopup(null);
              if (recordId) session.selectEngine(recordId, value as Engine);
            }}
            label={t('settingsService')}
            items={engineItems}
            t={t}
            searchable={false}
            menuWidth={220}
            triggerTitle={t('switchTranslationService')}
            iconTrigger={serviceMeta.icon
              ? <ServiceMark icon={serviceMeta.icon} monochrome={'monochrome' in serviceMeta} className="clipboard-translate-service-icon" />
              : <ArrowLeftRight aria-hidden="true" />}
            side="bottom"
            align="end"
            disabled={dropdownsDisabled}
            swallowOutside
            open={popup === 'engine'}
            onOpenChange={(open) => setPopup(open ? 'engine' : null)}
          />
        </span>
      </div>
    </header>
    <HistoryList
      scrollOnly
      shouldIgnorePageKey={(event) => Boolean(snapshot.window.recordsEditorOpen) || Boolean(document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR)) || isDetailPageScrollBound(event, snapshot)}
      active={renderTranslate}
      contentKey={`${recordId ?? ''}:${currentTab}:${activeEngine}:${activeResult.length}:${draft.length}:${activeSlotError ?? ''}:${sourceContextError ?? ''}:${activeSlotUnsupported ?? ''}:${taskStatus ?? ''}:${activeColumnPending}`}
      scrollLabel={currentTab === 'source' ? t('scrollSourceAria') : t('scrollTranslationAria')}
      list={resultList}
      pinnedList={resultPinned}
      pinned={[]}
      onNearEnd={() => {}}
    >
      {currentTab === 'source'
        ? <div className="clipboard-translate-result" role="region" aria-label={t('sourceLabel')}>
          {draft && <div className="clipboard-detail-text">{draft}</div>}
          {displayedSourceContextError && <div className="result-error">
            <span role="alert">{displayedSourceContextError}</span>
            {retryCurrent && <div className="translation-error-actions">{retryCurrent}</div>}
          </div>}
          {notice && <div className="translation-status with-results"><span role="status">{t(notice)}</span></div>}
        </div>
        : <div className="clipboard-translate-result" role="region" aria-busy={activeColumnPending || undefined} aria-label={currentTab === 'secondary' ? t('secondaryLanguage') : t('primaryLanguage')}>
          {activeResult && <div className="clipboard-detail-text">{activeResult}</div>}
          {activeColumnPending && <div className="translation-detail-skeleton" aria-hidden="true"><span /><span /><span /></div>}
          {activeSlotError && <div className="result-error">
            <span role="alert">{displayedSlotError}</span>
            {(languagePackAction(activeSlotError) || retryCurrent || retryElsewhere.length > 0) && (
              <div className="translation-error-actions">
                {languagePackAction(activeSlotError)}{retryCurrent}{retryElsewhere}
              </div>
            )}
          </div>}
          {taskStatus && !activeSlotError && <div className={activeResult ? 'translation-status with-results' : 'translation-status'}>
            <span role="status">{taskStatus}</span>
            {(activeSlotUnsupported === 'source' || retryElsewhere.length > 0) && (
              <div className="translation-error-actions">
                {activeSlotUnsupported === 'source' && recordId && (
                  <button type="button" onClick={() => session.changeLanguage(recordId, 'source', 'auto')}>
                    {t('switchSourceToAuto')}
                  </button>
                )}
                {retryElsewhere}
              </div>
            )}
          </div>}
        </div>}
    </HistoryList>
    <footer className="clipboard-detail-metadata">
      <div><span>{t('translateMetaLanguage')}</span><span>{activeMetaLanguageLabel}</span></div>
      <div data-meta="characters"><span>{t('translateMetaCharacters')}</span><span>{characterCountText}</span></div>
      <div>
        <span>{t('translateMetaService')}</span>
        <span className="history-row-heading">
          {serviceMeta.icon && <ServiceMark icon={serviceMeta.icon} monochrome={'monochrome' in serviceMeta} className="history-origin" />}
          <span className="history-languages">{serviceMeta.name}</span>
        </span>
      </div>
    </footer>
    <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
  </>;
}

export function ClipboardDetailTranslateHost({
  t,
  snapshot,
  command,
  native,
  active,
  translateActive,
  renderTranslate = translateActive,
  recordId,
  busy,
  onExitTranslate,
  invalidateIfTextChangedRef,
  onTranslateBusyChange,
  onTranslatePainted,
}: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & {
  active: boolean;
  translateActive: boolean;
  renderTranslate?: boolean;
  recordId: string | null;
  busy: boolean;
  onExitTranslate: () => Promise<boolean> | void;
  invalidateIfTextChangedRef?: MutableRefObject<((recordId: string, text: string) => void) | null>;
  onTranslateBusyChange?: (busy: boolean) => void;
  onTranslatePainted?: () => void;
}) {
  const session = useClipboardTranslationSession({
    snapshot,
    command,
    native,
    active,
    translateActive,
    keepEntryVisible: renderTranslate,
    recordId,
    openNamiToTranslate: t('openNamiToTranslate'),
    clipboardReadError: t('clipboardReadError'),
    translationFailed: t('translationFailed'),
  });

  useEffect(() => {
    if (!invalidateIfTextChangedRef) return;
    invalidateIfTextChangedRef.current = session.invalidateIfTextChanged;
    return () => {
      invalidateIfTextChangedRef.current = null;
    };
  }, [invalidateIfTextChangedRef, session.invalidateIfTextChanged]);

  const translateBusy = Boolean(
    translateActive
    && (session.entry?.slots.some((slot) => slot.pending)
      || session.entry?.retryingSlots.some(Boolean)),
  );

  useEffect(() => {
    onTranslateBusyChange?.(translateBusy);
  }, [onTranslateBusyChange, translateBusy]);

  useEffect(() => () => {
    onTranslateBusyChange?.(false);
  }, [onTranslateBusyChange]);

  useLayoutEffect(() => {
    if (translateActive && renderTranslate) {
      onTranslatePainted?.();
    }
  }, [translateActive, renderTranslate, recordId, snapshot.window.detailRevealRevision, onTranslatePainted]);

  if (!renderTranslate) return null;

  return (
    <ClipboardDetailTranslate
      t={t}
      snapshot={snapshot}
      command={command}
      native={native}
      active={translateActive}
      renderTranslate={renderTranslate}
      recordId={recordId}
      busy={busy}
      session={session}
      onExitTranslate={onExitTranslate}
    />
  );
}
