import { useEffect, useId, useState } from 'react';
import type { ViewProps } from '../App';
import type { WindowPositionMode } from '../shared/contracts';
import { autoDetectOption, languageName, providerLanguages, supportsLanguage, supportsTranslation } from '../shared/languages';
import { availableTranslationServices, translationServices } from '../shared/translationServices';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { type Translate } from '../shared/i18n';
import { SettingsField, windowPositionItems } from './SettingsField';

export function TranslationSettings({ t, snapshot, command, native }: Omit<ViewProps, 'activity'>) {
  const id = useId();
  const preferences = snapshot.translationPreferences;
  const autoFallback = preferences.autoFallback ?? true;
  const quickTranslateEnabled = preferences.quickTranslateEnabled ?? true;
  const autofillSelectedText = preferences.autofillSelectedText ?? true;
  const quickTranslateWindowPosition = preferences.windowPositionMode ?? 'center';
  const appleSelected = preferences.engine === 'apple';
  const appleAvailable = snapshot.capabilities.appleTranslation;
  const selectionAvailable = snapshot.capabilities.selection;
  const storageUnavailable = native && Boolean(snapshot.storageError);
  const unavailableLabel = storageUnavailable ? t('storageUnavailable') : undefined;
  const [open, setOpen] = useState<'engine' | 'source' | 'primary' | 'secondary' | 'windowPosition' | null>(null);
  const sourceItems = providerLanguages(preferences.engine, 'source', t);
  const targetItems = providerLanguages(preferences.engine, 'target', t);
  const languagesAvailable = supportsTranslation(preferences.engine, preferences.sourceLanguage, [preferences.primaryLanguage, preferences.secondaryLanguage]);
  const selectedLabel = (value: string, side: 'source' | 'target') => supportsLanguage(preferences.engine, side, value) ? undefined : `${languageName(value, t)} (${t('languageUnavailable')})`;
  const needsAccessibilityPermission = quickTranslateEnabled
    && selectionAvailable
    && autofillSelectedText
    && snapshot.capabilities.accessibilityPermission
    && !snapshot.accessibility;

  useEffect(() => { setOpen(null); }, [snapshot.locale]);
  useEffect(() => {
    if (!quickTranslateEnabled && open === 'windowPosition') setOpen(null);
  }, [quickTranslateEnabled, open]);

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
            label={t('translationAutoFallback')}
            labelId={`${id}-auto-fallback-label`}
            t={t}
          >
            {unavailableLabel ? (
              <span className="settings-badge">{unavailableLabel}</span>
            ) : (
              <input
                id="translation-auto-fallback"
                type="checkbox"
                className="settings-checkbox"
                aria-labelledby={`${id}-auto-fallback-label`}
                checked={autoFallback}
                onChange={(event) => void command('translation_preferences_set', { autoFallback: event.target.checked })}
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
            t={t}
          >
            <div className="settings-field-actions">
              <button type="button" className="settings-action" onClick={() => void command('translation_language_settings_open')}>
                {t('openTranslationLanguages')}
              </button>
            </div>
          </SettingsField>
        </div>}
        {appleSelected && !appleAvailable && <p className="settings-field-note" role="status">{t('appleTranslateUnavailable')}</p>}
        {!languagesAvailable && <p className="settings-field-note" role="status">{t('languageNotSupported')}</p>}
      </div>
    </section>

    <section aria-labelledby="translation-quick-heading">
      <div className="settings-section-heading clipboard-section-heading" data-setting-key="translation.quickTranslateEnabled">
        <h2 id="translation-quick-heading">{t('quickTranslate')}</h2>
        {unavailableLabel ? (
          <span className="settings-badge">{unavailableLabel}</span>
        ) : (
          <input
            id="translation-quick-enabled"
            type="checkbox"
            className="settings-checkbox"
            aria-label={t('enableQuickTranslate')}
            checked={quickTranslateEnabled}
            onChange={(event) => void command('translation_preferences_set', { quickTranslateEnabled: event.target.checked })}
          />
        )}
      </div>
      <div className="clipboard-capture-cards" data-dimmed={!quickTranslateEnabled || undefined}>
        <div className="settings-group">
          <div className="settings-search-row" data-setting-key="translation.windowPosition">
            <SettingsField htmlFor="translation-window-position-mode" label={t('windowPosition')} t={t}>
              {unavailableLabel ? (
                <span className="settings-badge">{unavailableLabel}</span>
              ) : (
                <SearchableDropdown
                  id="translation-window-position-mode"
                  value={quickTranslateWindowPosition}
                  disabled={!quickTranslateEnabled}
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
          <div className="settings-search-row" data-setting-key="translation.autofillSelectedText">
            <SettingsField
              label={t('autofillSelectedText')}
              labelId={`${id}-autofill-label`}
              t={t}
            >
              {storageUnavailable || !selectionAvailable ? (
                <span className="settings-badge">{storageUnavailable ? t('storageUnavailable') : t('platformUnavailable')}</span>
              ) : (
                <input
                  id="translation-autofill-selected-text"
                  type="checkbox"
                  className="settings-checkbox"
                  aria-labelledby={`${id}-autofill-label`}
                  disabled={!quickTranslateEnabled}
                  checked={autofillSelectedText}
                  onChange={(event) => void command('translation_preferences_set', { autofillSelectedText: event.target.checked })}
                />
              )}
            </SettingsField>
          </div>
          {needsAccessibilityPermission && <div className="settings-search-row" data-setting-key="translation.accessibility">
            <SettingsField
              label={t('accessibility')}
              subtitle={t('quickTranslatePermissionNote')}
              t={t}
            >
              <div className="settings-field-actions">
                <button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request')}>
                  {t('requestPermission')}
                </button>
              </div>
            </SettingsField>
          </div>}
        </div>
      </div>
    </section>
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
  return <div className="settings-search-row" data-setting-key={settingKey}>
    <SettingsField label={label} subtitle={subtitle} t={t}>
      {unavailableLabel ? <span className="settings-badge">{unavailableLabel}</span> :
        <SearchableDropdown label={label} value={value} items={items} open={open} onOpenChange={onOpenChange} onChange={onChange} t={t} side="bottom" searchable={searchable} settings menuWidth={menuWidth} valueLabel={valueLabel} />}
    </SettingsField>
  </div>;
}
