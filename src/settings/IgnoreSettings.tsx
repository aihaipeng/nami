import type { ViewProps } from '../App';
import { ClipboardIgnoreRules, useClipboardOptions } from './ClipboardOptions';

export function IgnoreSettings({ t, snapshot, native, activity }: Pick<ViewProps, 't' | 'snapshot' | 'native'> & Partial<Pick<ViewProps, 'activity'>>) {
  const canManage = native && !snapshot.storageError;
  const options = useClipboardOptions(canManage, activity);
  const canCapture = canManage && snapshot.capabilities.clipboardWrite;
  const storageUnavailable = Boolean(snapshot.storageError);

  return <div className="settings-sections">
    {options.loadError && <div className="clipboard-load-error" role="alert">
      <span>{t('clipboardSettingsLoadFailed')}</span>
      <button type="button" className="settings-action" onClick={options.retry}>{t('retry')}</button>
    </div>}

    <ClipboardIgnoreRules t={t} state={options} available={canCapture} storageUnavailable={storageUnavailable} />
  </div>;
}
