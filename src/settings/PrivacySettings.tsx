import { Check, RefreshCw } from 'lucide-react';
import type { ViewProps } from '../App';
import { ClipboardIgnoreRules, useClipboardOptions } from './ClipboardOptions';
import { SettingsField } from './SettingsField';

export function PrivacySettings({ t, snapshot, command, native, activity }: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & Partial<Pick<ViewProps, 'activity'>>) {
  const canManage = native && !snapshot.storageError;
  const options = useClipboardOptions(canManage, activity);
  const canCapture = canManage && snapshot.capabilities.clipboardWrite;
  const storageUnavailable = Boolean(snapshot.storageError);

  return <div className="settings-sections">
    {options.loadError && <div className="clipboard-load-error" role="alert">
      <span>{t('clipboardSettingsLoadFailed')}</span>
      <button type="button" className="settings-action" onClick={options.retry}>{t('retry')}</button>
    </div>}

    <section aria-labelledby="settings-permission">
      <div className="settings-section-heading">
        <h2 id="settings-permission">{t('systemPermission')}</h2>
      </div>
      {snapshot.capabilities.accessibilityPermission ? <div className="settings-group">
        <div className="settings-search-row" data-setting-key="privacy.accessibility">
          <SettingsField label={t('accessibility')} subtitle={t('required')} t={t}>
            <div className="settings-field-actions">
              <span className="settings-badge">
                {snapshot.accessibility ? <><Check aria-hidden="true" />{t('granted')}</> : t('notGranted')}
              </span>
              <button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request')}>
                {t('requestPermission')}
              </button>
              <button
                type="button"
                className="settings-action clipboard-icon-button"
                disabled={!native}
                title={t('refreshPermission')}
                aria-label={t('refreshPermission')}
                onClick={() => void command('app_snapshot')}
              >
                <RefreshCw aria-hidden="true" />
              </button>
            </div>
          </SettingsField>
        </div>
      </div> : <p className="settings-callout" data-setting-key="privacy.accessibility">{t('settingsPermissionUnavailable')}</p>}
    </section>

    <ClipboardIgnoreRules t={t} state={options} available={canCapture} storageUnavailable={storageUnavailable} />
  </div>;
}
