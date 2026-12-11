import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { GripVertical } from 'lucide-react';
import type { ViewProps } from '../App';
import {
  DEFAULT_TRANSLATION_RESULT_ORDER,
  normalizeTranslationResultOrder,
  sameTranslationResultOrder,
  type TranslationResultItem,
  type WindowPositionMode,
} from '../shared/contracts';
import { autoDetectOption, languageName, providerLanguages, supportsLanguage, supportsTranslation } from '../shared/languages';
import { availableTranslationServices, translationFallbackChain, translationServices } from '../shared/translationServices';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { type MessageKey, type Translate } from '../shared/i18n';
import { shortcutTitles } from '../shared/shortcuts';
import { SettingsField, SettingsWarningBanner, windowPositionItems } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import { ShortcutCapture, ShortcutRow, useGlobalShortcutRecorder } from './ShortcutCapture';

const RESULT_ITEM_LABEL_KEYS: Record<TranslationResultItem, MessageKey> = {
  primary: 'translateTabPrimary',
  secondary: 'translateTabSecondary',
  source: 'translateTabSource',
  image: 'clipboardImage',
};

const RESULT_ORDER_DRAG_THRESHOLD_PX = 4;
const RESULT_ORDER_TRACK_GAP_PX = 8;

function moveResultItem(
  list: readonly TranslationResultItem[],
  from: number,
  to: number,
): TranslationResultItem[] {
  if (from === to) return [...list];
  const next = [...list];
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, moved);
  return next;
}

export function TranslationSettings({ t, snapshot, command, native }: Omit<ViewProps, 'activity'>) {
  const id = useId();
  const toast = useSettingsToast();
  const recorder = useGlobalShortcutRecorder({ snapshot, native, t });
  const preferences = snapshot.translationPreferences;
  const autoFallback = preferences.autoFallback ?? true;
  const quickTranslateEnabled = preferences.quickTranslateEnabled ?? true;
  const screenshotTranslateEnabled = preferences.screenshotTranslateEnabled ?? true;
  const autofillSelectedText = preferences.autofillSelectedText ?? true;
  const quickTranslateWindowPosition = preferences.windowPositionMode ?? 'center';
  const savedResultOrder = useMemo(
    () => normalizeTranslationResultOrder(preferences.resultOrder),
    [preferences.resultOrder],
  );
  const [optimisticOrder, setOptimisticOrder] = useState<TranslationResultItem[] | null>(null);
  const [savingToggle, setSavingToggle] = useState<'autoFallback' | 'quick' | 'autofill' | 'screenshot' | null>(null);
  const resultOrder = optimisticOrder ?? savedResultOrder;
  const appleSelected = preferences.engine === 'apple';
  const appleAvailable = snapshot.capabilities.appleTranslation;
  const selectionAvailable = snapshot.capabilities.selection;
  const screenshotAvailable = snapshot.capabilities.screenshotTranslation;
  const storageUnavailable = native && Boolean(snapshot.storageError);
  const unavailableLabel = storageUnavailable ? t('storageUnavailable') : undefined;
  const [open, setOpen] = useState<'engine' | 'source' | 'primary' | 'secondary' | 'windowPosition' | null>(null);
  const sourceItems = providerLanguages(preferences.engine, 'source', t);
  const targetItems = providerLanguages(preferences.engine, 'target', t);
  const languagesAvailable = supportsTranslation(preferences.engine, preferences.sourceLanguage, [preferences.primaryLanguage, preferences.secondaryLanguage]);
  const fallbackLanguagesAvailable = !languagesAvailable
    && autoFallback
    && [preferences.primaryLanguage, preferences.secondaryLanguage].every((target) => (
      translationFallbackChain(preferences.engine, appleAvailable).some((candidate) => (
        supportsTranslation(candidate, preferences.sourceLanguage, [target])
      ))
    ));
  const selectedLabel = (value: string, side: 'source' | 'target') => supportsLanguage(preferences.engine, side, value) ? undefined : `${languageName(value, t)} (${t('languageUnavailable')})`;
  const canCheckAccessibility = snapshot.capabilities.accessibilityPermission && !snapshot.accessibility;
  const needsSelectionAccessibility = quickTranslateEnabled
    && selectionAvailable
    && autofillSelectedText
    && canCheckAccessibility;
  const needsCursorAccessibility = (quickTranslateEnabled || screenshotTranslateEnabled)
    && quickTranslateWindowPosition === 'cursor'
    && canCheckAccessibility
    && !needsSelectionAccessibility;
  const needsScreenRecordingPermission = screenshotAvailable
    && screenshotTranslateEnabled
    && snapshot.capabilities.screenRecordingPermission
    && !snapshot.screenRecording;
  const popupDimmed = !quickTranslateEnabled && !screenshotTranslateEnabled;
  const autoFallbackSubtitle = appleSelected && autoFallback
    ? `${t('translationAutoFallbackSubtitle')}；${t('translationAppleFallbackCloudNote')}`
    : t('translationAutoFallbackSubtitle');

  useEffect(() => { setOpen(null); }, [snapshot.locale]);
  useEffect(() => { setOptimisticOrder(null); }, [savedResultOrder]);

  async function saveToggle(
    key: 'autoFallback' | 'quick' | 'autofill' | 'screenshot',
    patch: Record<string, boolean>,
  ) {
    if (savingToggle !== null) return;
    setSavingToggle(key);
    try {
      await command('translation_preferences_set', patch);
    } finally {
      setSavingToggle(null);
    }
  }

  async function saveResultOrder(next: TranslationResultItem[], isReset = false) {
    if (sameTranslationResultOrder(next, resultOrder)) return;
    setOptimisticOrder(next);
    if (!native) {
      void command('translation_preferences_set', { resultOrder: next });
      if (isReset) toast.success(t('settingsResetDone'));
      return;
    }
    try {
      await invoke('translation_preferences_set', { resultOrder: next });
      if (isReset) toast.success(t('settingsResetDone'));
    } catch {
      setOptimisticOrder(null);
      toast.error(t('settingsSaveFailed'));
    }
  }

  function renderInlineShortcut(action: 'openTranslation' | 'screenshotTranslation', supported: boolean, active: boolean) {
    const title = t(shortcutTitles[action]);
    const unavailable = storageUnavailable
      ? t('storageUnavailable')
      : supported
        ? undefined
        : t('platformUnavailable');
    return <ShortcutRow
      title={t('shortcutActionAriaLabel').replace('{action}', title)}
      label={t('shortcutActionAriaLabel').replace('{action}', title)}
      binding={preferences.shortcuts[action]}
      macos={recorder.macos}
      unavailable={unavailable}
      dimmed={!unavailable && !active}
      recording={recorder.recording?.domain === 'translation' && recorder.recording.action === action}
      saving={recorder.savingTranslation === action}
      onToggle={() => recorder.toggleRecorder({ domain: 'translation', action })}
      onClear={() => void recorder.saveTranslation(action, null)}
      t={t}
    />;
  }

  return <div className="settings-sections">
    <section aria-labelledby="translation-languages-heading">
      <div className="settings-section-heading">
        <h2 id="translation-languages-heading">{t('settingsServiceAndLanguages')}</h2>
      </div>
      <div className="settings-group">
        <SettingsChoice
          settingKey="translation.engine"
          label={t('settingsService')}
          value={preferences.engine}
          open={open === 'engine'}
          onOpenChange={(value) => setOpen(value ? 'engine' : null)}
          searchable={false}
          menuWidth={240}
          items={availableTranslationServices(appleAvailable)}
          valueLabel={appleSelected && !appleAvailable ? translationServices.apple.name : undefined}
          unavailableLabel={unavailableLabel}
          onChange={(engine) => void command('translation_preferences_set', { engine })}
          t={t}
        />
        <div className="settings-search-row" data-setting-key="translation.autoFallback">
          <SettingsField
            htmlFor={unavailableLabel ? undefined : 'translation-auto-fallback'}
            label={t('translationAutoFallback')}
            subtitle={autoFallbackSubtitle}
            subtitleId={unavailableLabel ? undefined : `${id}-auto-fallback-subtitle`}
          >
            {unavailableLabel ? (
              <span className="settings-badge">{unavailableLabel}</span>
            ) : (
              <input
                id="translation-auto-fallback"
                type="checkbox"
                className="settings-checkbox"
                aria-describedby={`${id}-auto-fallback-subtitle`}
                aria-disabled={savingToggle === 'autoFallback' || undefined}
                checked={autoFallback}
                onChange={(event) => void saveToggle('autoFallback', { autoFallback: event.target.checked })}
              />
            )}
          </SettingsField>
        </div>
        <SettingsChoice
          settingKey="translation.sourceLanguage"
          label={t('settingsSource')}
          value={preferences.sourceLanguage}
          open={open === 'source'}
          onOpenChange={(value) => setOpen(value ? 'source' : null)}
          items={[autoDetectOption(t), ...sourceItems]}
          valueLabel={selectedLabel(preferences.sourceLanguage, 'source')}
          unavailableLabel={unavailableLabel}
          onChange={(sourceLanguage) => void command('translation_preferences_set', { sourceLanguage })}
          t={t}
        />
        <SettingsChoice
          settingKey="translation.primaryLanguage"
          label={t('settingsPrimary')}
          value={preferences.primaryLanguage}
          open={open === 'primary'}
          onOpenChange={(value) => setOpen(value ? 'primary' : null)}
          items={targetItems}
          valueLabel={selectedLabel(preferences.primaryLanguage, 'target')}
          unavailableLabel={unavailableLabel}
          onChange={(primaryLanguage) => void command('translation_preferences_set', { primaryLanguage })}
          t={t}
        />
        <SettingsChoice
          settingKey="translation.secondaryLanguage"
          label={t('settingsSecondary')}
          value={preferences.secondaryLanguage}
          open={open === 'secondary'}
          onOpenChange={(value) => setOpen(value ? 'secondary' : null)}
          items={targetItems}
          valueLabel={selectedLabel(preferences.secondaryLanguage, 'target')}
          unavailableLabel={unavailableLabel}
          onChange={(secondaryLanguage) => void command('translation_preferences_set', { secondaryLanguage })}
          t={t}
        />
        {appleSelected && appleAvailable && <div className="settings-search-row" data-setting-key="translation.appleLanguages">
          <SettingsField
            label={t('appleTranslateLanguages')}
            subtitle={t('appleTranslateLanguagesSubtitle')}
          >
            <div className="settings-field-actions">
              <button type="button" className="settings-action" disabled={!native} onClick={() => void command('translation_language_settings_open')}>
                {t('openTranslationLanguages')}
              </button>
            </div>
          </SettingsField>
        </div>}
        {appleSelected && !appleAvailable && <SettingsWarningBanner role="status" message={t('appleTranslateUnavailable')} />}
        {!languagesAvailable && (
          <SettingsWarningBanner
            role="status"
            message={t(fallbackLanguagesAvailable ? 'languageFallbackNotice' : 'languageNotSupported')}
          />
        )}
      </div>
    </section>

    <section aria-labelledby="translation-quick-heading">
      <div className="settings-section-heading">
        <h2 id="translation-quick-heading">{t('translationTriggersHeading')}</h2>
      </div>
      <div className="settings-card-stack">
        <div className="settings-group">
          <div className="settings-search-row" data-setting-key="translation.quickTranslateEnabled">
            <SettingsField
              htmlFor={unavailableLabel ? undefined : 'translation-quick-enabled'}
              label={t('quickTranslate')}
            >
              {unavailableLabel ? (
                <span className="settings-badge">{unavailableLabel}</span>
              ) : (
                <input
                  id="translation-quick-enabled"
                  type="checkbox"
                  className="settings-checkbox"
                  aria-disabled={savingToggle === 'quick' || undefined}
                  checked={quickTranslateEnabled}
                  onChange={(event) => void saveToggle('quick', { quickTranslateEnabled: event.target.checked })}
                />
              )}
            </SettingsField>
          </div>
          {renderInlineShortcut('openTranslation', selectionAvailable, quickTranslateEnabled)}
          <div className="settings-search-row" data-setting-key="translation.autofillSelectedText">
            <SettingsField
              htmlFor={storageUnavailable || !selectionAvailable ? undefined : 'translation-autofill-selected-text'}
              label={t('autofillSelectedText')}
              dimmed={!quickTranslateEnabled}
            >
              {storageUnavailable || !selectionAvailable ? (
                <span className="settings-badge">{storageUnavailable ? t('storageUnavailable') : t('platformUnavailable')}</span>
              ) : (
                <input
                  id="translation-autofill-selected-text"
                  type="checkbox"
                  className="settings-checkbox"
                  aria-disabled={savingToggle === 'autofill' || undefined}
                  checked={autofillSelectedText}
                  onChange={(event) => void saveToggle('autofill', { autofillSelectedText: event.target.checked })}
                />
              )}
            </SettingsField>
          </div>
          {needsSelectionAccessibility && <SettingsWarningBanner
            settingKey="translation.accessibility"
            title={t('accessibility')}
            message={t('quickTranslatePermissionNote')}
            action={<button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request', { permission: 'accessibility' })}>
              {t('requestPermission')}
            </button>}
          />}
          <div className="settings-search-row" data-setting-key="translation.screenshotTranslateEnabled">
            <SettingsField
              htmlFor={storageUnavailable || !screenshotAvailable ? undefined : 'translation-screenshot-enabled'}
              label={t('screenshotTranslate')}
            >
              {storageUnavailable || !screenshotAvailable ? (
                <span className="settings-badge">{storageUnavailable ? t('storageUnavailable') : t('platformUnavailable')}</span>
              ) : (
                <input
                  id="translation-screenshot-enabled"
                  type="checkbox"
                  className="settings-checkbox"
                  aria-disabled={savingToggle === 'screenshot' || undefined}
                  checked={screenshotTranslateEnabled}
                  onChange={(event) => void saveToggle('screenshot', { screenshotTranslateEnabled: event.target.checked })}
                />
              )}
            </SettingsField>
          </div>
          {renderInlineShortcut('screenshotTranslation', screenshotAvailable, screenshotTranslateEnabled)}
          {needsScreenRecordingPermission && <SettingsWarningBanner
            settingKey="translation.screenRecording"
            title={t('screenRecording')}
            message={t('screenshotTranslatePermissionNote')}
            action={<button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request', { permission: 'screenRecording' })}>
              {t('requestPermission')}
            </button>}
          />}
        </div>

        <div className="settings-group" data-dimmed={popupDimmed || undefined}>
          <div className="settings-search-row" data-setting-key="translation.windowPosition">
            <SettingsField htmlFor={unavailableLabel ? undefined : 'translation-window-position-mode'} label={t('windowPosition')}>
              {unavailableLabel ? (
                <span className="settings-badge">{unavailableLabel}</span>
              ) : (
                <SearchableDropdown
                  id="translation-window-position-mode"
                  value={quickTranslateWindowPosition}
                  onChange={(mode) => void command('translation_preferences_set', { windowPositionMode: mode as WindowPositionMode })}
                  label={t('windowPosition')}
                  items={windowPositionItems(t)}
                  open={open === 'windowPosition'}
                  onOpenChange={(value) => setOpen(value ? 'windowPosition' : null)}
                  t={t}
                  side="bottom"
                  searchable={false}
                  settings
                />
              )}
            </SettingsField>
          </div>
          {needsCursorAccessibility && <SettingsWarningBanner
            title={t('accessibility')}
            message={t('windowPositionCursorPermissionNote')}
            action={<button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request', { permission: 'accessibility' })}>
              {t('requestPermission')}
            </button>}
          />}
          <div className="settings-search-row" data-setting-key="translation.resultOrder">
            <TranslationResultOrderRow
              order={resultOrder}
              unavailableLabel={unavailableLabel}
              imageDimmed={!screenshotTranslateEnabled || !screenshotAvailable}
              onChange={(next, isReset) => void saveResultOrder(next, isReset)}
              t={t}
            />
          </div>
        </div>
      </div>
    </section>

    {recorder.recording && recorder.canCapture && <ShortcutCapture onCancel={() => recorder.setRecording(null)} onCommit={recorder.commitRecording} />}
  </div>;
}

function TranslationResultOrderRow({ order, unavailableLabel, imageDimmed, onChange, t }: {
  order: TranslationResultItem[];
  unavailableLabel?: string;
  imageDimmed: boolean;
  onChange: (next: TranslationResultItem[], isReset?: boolean) => void;
  t: Translate;
}) {
  const headingId = useId();
  const trackRef = useRef<HTMLUListElement>(null);
  const cleanupRef = useRef<(() => void) | null>(null);
  const [liveAnnouncement, setLiveAnnouncement] = useState('');
  const [dragVisual, setDragVisual] = useState<{
    item: TranslationResultItem;
    offsetX: number;
    order: TranslationResultItem[];
  } | null>(null);

  useEffect(() => () => { cleanupRef.current?.(); }, []);

  const displayedOrder = dragVisual?.order ?? order;
  const isDefault = sameTranslationResultOrder(displayedOrder, DEFAULT_TRANSLATION_RESULT_ORDER);

  function announceMove(item: TranslationResultItem, targetIndex: number) {
    setLiveAnnouncement(
      t('translationResultOrderLiveMoved')
        .replace('{item}', t(RESULT_ITEM_LABEL_KEYS[item]))
        .replace('{index}', String(targetIndex + 1)),
    );
  }

  function startPointerDrag(event: PointerEvent<HTMLButtonElement>, item: TranslationResultItem, index: number) {
    if (unavailableLabel || event.button !== 0) return;
    cleanupRef.current?.();
    const target = event.currentTarget;
    const pointerId = event.pointerId;
    const widths: Record<TranslationResultItem, number> = {
      primary: 80,
      secondary: 80,
      source: 80,
      image: 80,
    };
    const pillNodes = trackRef.current?.querySelectorAll<HTMLElement>('.translation-order-pill') ?? [];
    for (const node of pillNodes) {
      const key = node.dataset.item as TranslationResultItem | undefined;
      const width = node.getBoundingClientRect().width;
      if (key && width > 0) widths[key] = width;
    }
    const slotLeft = (list: readonly TranslationResultItem[], slotIndex: number) => {
      let x = 0;
      for (let i = 0; i < slotIndex; i += 1) x += widths[list[i]] + RESULT_ORDER_TRACK_GAP_PX;
      return x;
    };
    const others = order.filter((entry) => entry !== item);
    const thresholds: number[] = [];
    let cursorX = 0;
    for (const other of others) {
      thresholds.push(cursorX + widths[other] / 2);
      cursorX += widths[other] + RESULT_ORDER_TRACK_GAP_PX;
    }
    const state = {
      item,
      startX: event.clientX,
      originLeft: slotLeft(order, index),
      draggedWidth: widths[item],
      currentIndex: index,
      moved: false,
      order: [...order],
    };

    try { target.setPointerCapture?.(pointerId); } catch {}

    const onMove = (moveEvent: globalThis.PointerEvent) => {
      if (moveEvent.pointerId !== pointerId) return;
      const deltaX = moveEvent.clientX - state.startX;
      if (!state.moved && Math.abs(deltaX) < RESULT_ORDER_DRAG_THRESHOLD_PX) return;
      state.moved = true;
      const draggedLeft = state.originLeft + deltaX;
      const draggedCenter = draggedLeft + state.draggedWidth / 2;
      let targetIndex = 0;
      for (const threshold of thresholds) {
        if (draggedCenter > threshold) targetIndex += 1;
      }
      if (targetIndex !== state.currentIndex) {
        state.order = moveResultItem(state.order, state.currentIndex, targetIndex);
        state.currentIndex = targetIndex;
      }
      const offsetX = draggedLeft - slotLeft(state.order, state.currentIndex);
      setDragVisual({ item: state.item, offsetX, order: [...state.order] });
    };

    const finish = (commit: boolean) => {
      cleanupRef.current?.();
      setDragVisual(null);
      if (commit && state.moved && !sameTranslationResultOrder(state.order, order)) {
        announceMove(state.item, state.currentIndex);
        onChange(state.order, false);
      }
    };

    const onUp = (upEvent: globalThis.PointerEvent) => {
      if (upEvent.pointerId !== pointerId) return;
      finish(true);
    };

    const onCancel = (cancelEvent: globalThis.PointerEvent) => {
      if (cancelEvent.pointerId !== pointerId) return;
      finish(false);
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onCancel);
    cleanupRef.current = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onCancel);
      try {
        if (target.hasPointerCapture?.(pointerId)) target.releasePointerCapture(pointerId);
      } catch {}
      cleanupRef.current = null;
    };
  }

  function handleKeyDown(event: KeyboardEvent<HTMLButtonElement>, item: TranslationResultItem, index: number) {
    if (unavailableLabel || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
    const delta = event.key === 'ArrowLeft' ? -1 : event.key === 'ArrowRight' ? 1 : 0;
    if (!delta) return;
    const targetIndex = index + delta;
    if (targetIndex < 0 || targetIndex >= order.length) return;
    event.preventDefault();
    const next = moveResultItem(order, index, targetIndex);
    announceMove(item, targetIndex);
    onChange(next, false);
    requestAnimationFrame(() => {
      trackRef.current?.querySelector<HTMLButtonElement>(`[data-item="${item}"]`)?.focus({ preventScroll: true });
    });
  }

  return <div className="translation-order-block">
    <div className="settings-field translation-order-header">
      <div className="settings-field-main">
        <span id={headingId} className="settings-field-content">{t('translationResultOrder')}</span>
        <p className="settings-field-subtitle">{t('translationResultOrderSubtitle')}</p>
      </div>
      {unavailableLabel ? (
        <span className="settings-badge">{unavailableLabel}</span>
      ) : (
        <div className="settings-field-actions">
          <button
            type="button"
            className="settings-action settings-section-reset"
            aria-label={t('translationResultOrderReset')}
            disabled={isDefault}
            onClick={() => onChange([...DEFAULT_TRANSLATION_RESULT_ORDER], true)}
          >
            {t('settingsResetSection')}
          </button>
        </div>
      )}
    </div>
    {!unavailableLabel && <>
      <ul
        ref={trackRef}
        className="translation-order-track"
        aria-labelledby={headingId}
      >
        {displayedOrder.map((item, index) => {
          const isDragging = dragVisual?.item === item;
          return <li key={item} className="translation-order-slot" data-item={item}>
            <button
              type="button"
              className="translation-order-pill"
              data-item={item}
              data-dragging={isDragging || undefined}
              data-dimmed={item === 'image' && imageDimmed ? 'true' : undefined}
              aria-description={t('translationResultOrderKeyboardHint')}
              style={isDragging ? { transform: `translateX(${dragVisual.offsetX}px)` } : undefined}
              onPointerDown={(event) => startPointerDrag(event, item, index)}
              onKeyDown={(event) => handleKeyDown(event, item, index)}
            >
              <GripVertical className="translation-order-grip" aria-hidden="true" />
              <span className="translation-order-label">{t(RESULT_ITEM_LABEL_KEYS[item])}</span>
            </button>
          </li>;
        })}
      </ul>
      <span className="sr-only" aria-live="polite" aria-atomic="true">{liveAnnouncement}</span>
    </>}
  </div>;
}

function SettingsChoice({ settingKey, label, subtitle, value, items, open, onOpenChange, onChange, t, searchable = true, menuWidth = 200, valueLabel, unavailableLabel }: {
  settingKey: string;
  label: string;
  subtitle?: string;
  value: string;
  items: readonly { code: string; name: string; searchText?: string; icon?: string; monochrome?: boolean }[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onChange: (value: string) => void;
  t: Translate;
  searchable?: boolean;
  menuWidth?: number;
  valueLabel?: string;
  unavailableLabel?: string;
}) {
  const controlId = useId();
  return <div className="settings-search-row" data-setting-key={settingKey}>
    <SettingsField htmlFor={unavailableLabel ? undefined : controlId} label={label} subtitle={subtitle}>
      {unavailableLabel ? <span className="settings-badge">{unavailableLabel}</span> :
        <SearchableDropdown id={controlId} label={label} value={value} items={items} open={open} onOpenChange={onOpenChange} onChange={onChange} t={t} side="bottom" searchable={searchable} settings menuWidth={menuWidth} valueLabel={valueLabel} />}
    </SettingsField>
  </div>;
}
