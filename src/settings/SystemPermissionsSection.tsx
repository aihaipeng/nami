import { ArrowUpRight, Check } from 'lucide-react';
import type { ViewProps } from '../App';
import { SettingsField } from './SettingsField';

type SystemPermissionId = 'accessibility' | 'screenRecording' | 'fullDiskAccess';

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
      settingKey: 'system.accessibility',
      label: t('accessibility'),
      help: t('accessibilityPermissionSubtitle'),
      actionLabel: t('requestPermission'),
    },
    {
      id: 'screenRecording' as const,
      available: snapshot.capabilities.screenRecordingPermission,
      granted: snapshot.screenRecording,
      settingKey: 'system.screenRecording',
      label: t('screenRecording'),
      help: t('screenRecordingPermissionSubtitle'),
      actionLabel: t('requestPermission'),
    },
    {
      id: 'fullDiskAccess' as const,
      available: snapshot.capabilities.fullDiskAccessPermission,
      granted: snapshot.fullDiskAccess,
      settingKey: 'system.fullDiskAccess',
      label: t('fullDiskAccess'),
      help: t('fullDiskAccessPermissionSubtitle'),
      actionLabel: t('requestPermission'),
    },
  ].filter((row) => row.available);

  if (rows.length === 0 && snapshot.capabilities.platform === 'windows') {
    return null;
  }

  const request = (permission: SystemPermissionId) => {
    void command('permission_request', { permission });
  };

  return <section aria-labelledby="settings-permission">
    <div className="settings-section-heading">
      <h2 id="settings-permission">{t('systemPermission')}</h2>
    </div>
    {rows.length > 0 ? <div className="settings-group">
      {rows.map((row) => {
        const labelId = `settings-perm-label-${row.id}`;
        return <div key={row.id} className="settings-search-row" data-setting-key={row.settingKey}>
          <SettingsField label={row.label} labelId={labelId} help={row.help}>
            {row.granted ? (
              <span className="settings-perm-pill" data-state="granted">
                <Check aria-hidden="true" />
                <span>{t('granted')}</span>
              </span>
            ) : (
              <button
                type="button"
                className="settings-perm-pill settings-perm-action"
                data-state="action"
                aria-describedby={labelId}
                disabled={!native}
                onClick={() => request(row.id)}
              >
                <ArrowUpRight aria-hidden="true" />
                <span>{row.actionLabel}</span>
              </button>
            )}
          </SettingsField>
        </div>;
      })}
    </div> : <p className="settings-callout" data-setting-key="system.accessibility">{t('settingsPermissionUnavailable')}</p>}
  </section>;
}
