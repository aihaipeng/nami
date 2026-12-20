import { useEffect, useId, useState } from 'react';
import type { ViewProps } from '../App';
import { type WindowPositionMode } from '../shared/contracts';
import { autoDetectOption, languageName, providerLanguages, supportsLanguage, supportsTranslation } from '../shared/languages';
import { availableTranslationServices, translationFallbackChain, translationServices } from '../shared/translationServices';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { type Translate } from '../shared/i18n';
import { SettingsField, SettingsWarningBanner, windowPositionItems } from './SettingsField';

export function TranslationSettings({ t, snapshot, command, native }: Omit<ViewProps, 'activity'>) {
  const preferences = snapshot.translationPreferences;
  const autoFallback = preferences.autoFallback ?? true;
  const quickTranslateEnabled = preferences.quickTranslateEnabled ?? true;
  const screenshotTranslateEnabled = preferences.screenshotTranslateEnabled ?? true;
  const autofillSelectedText = preferences.autofillSelectedText ?? true;
  const quickTranslateWindowPosition = preferences.windowPositionMode ?? 'center';
  const [savingToggle, setSavingToggle] = useState<'autoFallback' | 'quick' | 'autofill' | 'screenshot' | null>(null);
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

  useEffect(() => { setOpen(null); }, [snapshot.locale]);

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
          menuWidth={220}
          items={availableTranslationServices(appleAvailable)}
          valueLabel={appleSelected && !appleAvailable ? translationServices.apple.name : undefined}
          unavailableLabel={unavailableLabel}
          onChange={(engine) => void command('translation_preferences_set', { engine })}
          t={t}
        />
        {appleSelected && appleAvailable && <div className="settings-search-row" data-setting-key="translation.appleLanguages">
          <SettingsField
            label={t('appleTranslateLanguages')}
            help={t('appleTranslateLanguagesSubtitle')}
          >
            <button type="button" className="settings-action" disabled={!native} onClick={() => void command('translation_language_settings_open')}>
              {t('openTranslationLanguages')}
            </button>
          </SettingsField>
        </div>}
        <div className="settings-search-row" data-setting-key="translation.autoFallback">
          <SettingsField
            htmlFor={unavailableLabel ? undefined : 'translation-auto-fallback'}
            label={t('translationAutoFallback')}
            help={t(appleSelected && appleAvailable ? 'translationAutoFallbackAppleSubtitle' : 'translationAutoFallbackSubtitle')}
          >
            {unavailableLabel ? (
              <span className="settings-badge">{unavailableLabel}</span>
            ) : (
              <input
                id="translation-auto-fallback"
                type="checkbox"
                className="settings-checkbox"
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
          help={t('translationSecondaryHelp')}
          value={preferences.secondaryLanguage}
          open={open === 'secondary'}
          onOpenChange={(value) => setOpen(value ? 'secondary' : null)}
          items={targetItems}
          valueLabel={selectedLabel(preferences.secondaryLanguage, 'target')}
          unavailableLabel={unavailableLabel}
          onChange={(secondaryLanguage) => void command('translation_preferences_set', { secondaryLanguage })}
          t={t}
        />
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
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="translation.quickTranslateEnabled">
          <SettingsField
            htmlFor={unavailableLabel ? undefined : 'translation-quick-enabled'}
            label={t('enableQuickTranslate')}
            help={t('quickTranslateEnableHelp')}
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
        <div className="settings-search-row" data-setting-key="translation.autofillSelectedText">
          <SettingsField
            htmlFor={storageUnavailable || !selectionAvailable ? undefined : 'translation-autofill-selected-text'}
            label={t('autofillSelectedText')}
            help={t('autofillSelectedTextHelp')}
            dimmed={!quickTranslateEnabled}
          >
            {storageUnavailable || !selectionAvailable ? (
              <span className="settings-badge">{storageUnavailable ? t('storageUnavailable') : t('platformUnavailable')}</span>
            ) : (
              <input
                id="translation-autofill-selected-text"
                type="checkbox"
                className="settings-checkbox"
                disabled={!quickTranslateEnabled}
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
            help={t('screenshotTranslateHelp')}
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
        {needsScreenRecordingPermission && <SettingsWarningBanner
          settingKey="translation.screenRecording"
          title={t('screenRecording')}
          message={t('screenshotTranslatePermissionNote')}
          action={<button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request', { permission: 'screenRecording' })}>
            {t('requestPermission')}
          </button>}
        />}
        <div className="settings-search-row" data-setting-key="translation.windowPosition">
          <SettingsField
            label={t('windowPosition')}
            dimmed={popupDimmed}
          >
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
                align="end"
                searchable={false}
                disabled={popupDimmed}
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
      </div>
    </section>
  </div>;
}

function SettingsChoice({ settingKey, label, help, value, items, open, onOpenChange, onChange, t, searchable = true, menuWidth = 200, valueLabel, unavailableLabel }: {
  settingKey: string;
  label: string;
  help?: string;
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
    <SettingsField label={label} help={help}>
      {unavailableLabel ? <span className="settings-badge">{unavailableLabel}</span> :
        <SearchableDropdown id={controlId} label={label} value={value} items={items} open={open} onOpenChange={onOpenChange} onChange={onChange} t={t} side="bottom" align="end" searchable={searchable} settings menuWidth={menuWidth} valueLabel={valueLabel} />}
    </SettingsField>
  </div>;
}
