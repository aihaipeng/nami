import { Check } from 'lucide-react';
import type { ViewProps } from '../App';
import { SettingsField } from './SettingsField';

type SystemPermissionId = 'accessibility' | 'screenRecording';

export function SystemPermissionsSection({
  t,
  snapshot,
  command,
  native,
}: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'>) {
  const rows = [
    {
      id: 'accessibility' as const,
      available: snapshot.capabilities.accessibilityPermission,
      granted: snapshot.accessibility,
      settingKey: 'general.accessibility',
      label: t('accessibility'),
      subtitle: t('accessibilityPermissionSubtitle'),
    },
    {
      id: 'screenRecording' as const,
      available: snapshot.capabilities.screenRecordingPermission,
      granted: snapshot.screenRecording,
      settingKey: 'general.screenRecording',
      label: t('screenRecording'),
      subtitle: t('screenRecordingPermissionSubtitle'),
    },
  ].filter((row) => row.available);

  const request = (permission: SystemPermissionId) => {
    void command('permission_request', { permission });
  };

  return <section aria-labelledby="settings-permission">
    <div className="settings-section-heading">
      <h2 id="settings-permission">{t('systemPermission')}</h2>
    </div>
    {rows.length > 0 ? <div className="settings-group">
      {rows.map((row) => <div key={row.id} className="settings-search-row" data-setting-key={row.settingKey}>
        <SettingsField label={row.label} subtitle={row.subtitle}>
          <div className="settings-field-actions">
            <span className="settings-badge" data-state={row.granted ? 'granted' : undefined}>
              {row.granted ? <><Check aria-hidden="true" />{t('granted')}</> : t('notGranted')}
            </span>
            {!row.granted && <button
              type="button"
              className="settings-action"
              disabled={!native}
              onClick={() => request(row.id)}
            >
              {t('requestPermission')}
            </button>}
          </div>
        </SettingsField>
      </div>)}
    </div> : <p className="settings-callout" data-setting-key="general.accessibility">{t('settingsPermissionUnavailable')}</p>}
  </section>;
}
