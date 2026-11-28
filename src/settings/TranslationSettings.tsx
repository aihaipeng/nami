import { useEffect, useState } from 'react';
import type { ViewProps } from '../App';
import { SPEECH_RATES } from '../shared/contracts';
import { languageName, providerLanguages, supportsLanguage, supportsTranslation } from '../shared/languages';
import { availableTranslationServices, translationServices } from '../shared/translationServices';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { type Translate } from '../shared/i18n';
import { SettingHintTip } from './SettingHintTip';
import { TranslationProxySettings } from './TranslationProxySettings';

export function TranslationSettings({ t, snapshot, command, native }: Omit<ViewProps, 'activity'>) {
  const preferences = snapshot.translationPreferences;
  const appleSelected = preferences.engine === 'apple';
  const appleAvailable = snapshot.capabilities.appleTranslation;
  const speechAvailable = snapshot.capabilities.speech;
  const storageUnavailable = native && Boolean(snapshot.storageError);
  const unavailableLabel = storageUnavailable ? t('storageUnavailable') : undefined;
  const [open, setOpen] = useState<'engine' | 'source' | 'primary' | 'secondary' | 'speechRate' | null>(null);
  const sourceItems = providerLanguages(preferences.engine, 'source');
  const targetItems = providerLanguages(preferences.engine, 'target');
  const speechRateItems = SPEECH_RATES.map((rate) => ({
    code: rate,
    name: rate === '1.0' ? t('speechRateDefault') : `${rate}×`,
  }));
  const languagesAvailable = supportsTranslation(preferences.engine, preferences.sourceLanguage, [preferences.primaryLanguage, ...(preferences.secondaryLanguage === 'none' ? [] : [preferences.secondaryLanguage])]);
  const selectedLabel = (value: string, side: 'source' | 'target') => value === 'none' || supportsLanguage(preferences.engine, side, value) ? undefined : `${languageName(value, t)} (${t('languageUnavailable')})`;
  useEffect(() => { setOpen(null); }, [snapshot.locale]);

  return <div className="settings-sections">
    <section aria-labelledby="translation-languages-heading">
      <div className="settings-section-heading">
        <h2 id="translation-languages-heading">{t('settingsLanguages')}</h2>
      </div>
      <div className="settings-group">
        <SettingsChoice label={t('settingsService')} hint={appleSelected && appleAvailable ? t('appleTranslateOnDevice') : undefined} value={preferences.engine} open={open === 'engine'} onOpenChange={(value) => setOpen(value ? 'engine' : null)} searchable={false} menuWidth={240}
          items={availableTranslationServices(appleAvailable)} valueLabel={appleSelected && !appleAvailable ? translationServices.apple.name : undefined}
          unavailableLabel={unavailableLabel}
          onChange={(engine) => void command('translation_preferences_set', { engine })} t={t} />
        <SettingsChoice label={t('settingsSource')} value={preferences.sourceLanguage} open={open === 'source'} onOpenChange={(value) => setOpen(value ? 'source' : null)}
          items={[{ code: 'auto', name: t('autoDetect') }, ...sourceItems]} valueLabel={selectedLabel(preferences.sourceLanguage, 'source')} unavailableLabel={unavailableLabel} onChange={(sourceLanguage) => void command('translation_preferences_set', { sourceLanguage })} t={t} />
        <SettingsChoice label={t('settingsPrimary')} value={preferences.primaryLanguage} open={open === 'primary'} onOpenChange={(value) => setOpen(value ? 'primary' : null)}
          items={targetItems} valueLabel={selectedLabel(preferences.primaryLanguage, 'target')} unavailableLabel={unavailableLabel} onChange={(primaryLanguage) => void command('translation_preferences_set', { primaryLanguage })} t={t} />
        <SettingsChoice label={t('settingsSecondary')} value={preferences.secondaryLanguage} open={open === 'secondary'} onOpenChange={(value) => setOpen(value ? 'secondary' : null)}
          items={[{ code: 'none', name: t('noneOption') }, ...targetItems]} valueLabel={selectedLabel(preferences.secondaryLanguage, 'target')} unavailableLabel={unavailableLabel} onChange={(secondaryLanguage) => void command('translation_preferences_set', { secondaryLanguage })} t={t} />
        {appleSelected && !appleAvailable && <p className="settings-field-note" role="status">{t('appleTranslateUnavailable')}</p>}
        {appleSelected && appleAvailable && <div className="settings-field"><button type="button" className="settings-action" onClick={() => void command('translation_language_settings_open')}>{t('openTranslationLanguages')}</button></div>}
        {!languagesAvailable && <p className="settings-field-note" role="status">{t('languageNotSupported')}</p>}
      </div>
    </section>
    {speechAvailable && <section aria-labelledby="translation-speech-heading">
      <div className="settings-section-heading">
        <h2 id="translation-speech-heading">{t('settingsSpeech')}</h2>
      </div>
      <div className="settings-group">
        <SettingsChoice label={t('settingsSpeechRate')} value={preferences.speechRate} open={open === 'speechRate'} onOpenChange={(value) => setOpen(value ? 'speechRate' : null)}
          items={speechRateItems} searchable={false} menuWidth={180} unavailableLabel={unavailableLabel}
          onChange={(speechRate) => void command('translation_preferences_set', { speechRate })} t={t} />
        <div className="settings-field">
          <div className="settings-shortcut-name">
            <span className="settings-field-content">{t('settingsSystemVoices')}</span>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('settingsSystemVoices'))} text={t('speechVoicesHint')} />
          </div>
          <button type="button" className="settings-action" disabled={!native} onClick={() => void command('speech_settings_open')}>{t('openSpeechVoices')}</button>
        </div>
      </div>
    </section>}
    <TranslationProxySettings t={t} preferences={preferences} native={native} command={command} storageUnavailable={storageUnavailable} />
  </div>;
}

function SettingsChoice({ label, hint, value, items, open, onOpenChange, onChange, t, searchable = true, menuWidth = 200, valueLabel, unavailableLabel }: {
  label: string; hint?: string; value: string; items: readonly { code: string; name: string }[]; open: boolean; onOpenChange: (open: boolean) => void; onChange: (value: string) => void; t: Translate; searchable?: boolean; menuWidth?: number; valueLabel?: string; unavailableLabel?: string;
}) {
  return <div className="settings-field">
    {hint ? <div className="settings-shortcut-name">
      <span className="settings-field-content">{label}</span>
      <SettingHintTip label={t('shortcutHintLabel').replace('{title}', label)} text={hint} />
    </div> : <span className="settings-field-content">{label}</span>}
    {unavailableLabel ? <span className="settings-badge">{unavailableLabel}</span> :
      <SearchableDropdown label={label} value={value} items={items} open={open} onOpenChange={onOpenChange} onChange={onChange} t={t} side="bottom" searchable={searchable} settings menuWidth={menuWidth} valueLabel={valueLabel} />}
  </div>;
}
