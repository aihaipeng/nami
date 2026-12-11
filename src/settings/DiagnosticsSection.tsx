import { FolderOpen } from 'lucide-react';
import type { Translate } from '../shared/i18n';
import { useStorageLocationInfo } from './storageLocation';

export function DiagnosticsSection({
  t,
  locationsAvailable,
}: {
  t: Translate;
  locationsAvailable: boolean;
}) {
  const {
    location,
    locationError,
    reloadLocation,
    locationBusy,
    openDirectory,
  } = useStorageLocationInfo(locationsAvailable, t);

  return <section aria-labelledby="settings-diagnostics-heading">
    <div className="settings-section-heading">
      <h2 id="settings-diagnostics-heading">{t('settingsDiagnosticsHeading')}</h2>
    </div>
    <div className="settings-group">
      <div className="settings-search-row" data-setting-key="system.logDir">
        <div className="settings-field storage-location-item">
          <div className="settings-field-main">
            <span className="settings-field-content">{t('storageLogDir')}</span>
            <p className="settings-field-subtitle">{t('storageLogDirDescription')}</p>
          </div>
          <div className="storage-location-detail">
            <p className="storage-location-path" title={location?.logDir ?? undefined}>{location?.logDir ?? '—'}</p>
            <div className="storage-location-actions">
              <button
                type="button"
                className="settings-action clipboard-icon-button"
                title={t('storageOpenLogFolder')}
                aria-label={t('storageOpenLogFolder')}
                disabled={!locationsAvailable || locationBusy !== null}
                onClick={() => void openDirectory('openLog', 'storage_open_log_dir')}
              >
                <FolderOpen aria-hidden="true" />
              </button>
            </div>
          </div>
        </div>
      </div>
      {locationError && <div className="settings-field" role="alert">
        <span className="settings-field-content settings-error">{t('nativeError')}</span>
        <button type="button" className="settings-action" onClick={reloadLocation}>{t('retry')}</button>
      </div>}
    </div>
  </section>;
}
