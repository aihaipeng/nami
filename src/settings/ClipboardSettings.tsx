import { useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import { resolveLanguage } from '../shared/i18n';
import { defaultClipboardSearch } from '../shared/clipboardSearch';
import { normalizeClipboardImageHeight } from '../shared/clipboardShortcuts';
import { ClipboardCaptureSizeLimits, ClipboardReuseSettings, useClipboardOptions } from './ClipboardOptions';
import { SettingsField } from './SettingsField';

const rows = [
  { kind: 'text', label: 'text', settingKey: 'clipboard.typeText' },
  { kind: 'image', label: 'clipboardImages', settingKey: 'clipboard.typeImage' },
  { kind: 'files', label: 'clipboardFiles', settingKey: 'clipboard.typeFiles' },
] as const;

export function ClipboardSettings({ t, snapshot, command, native, activity }: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & Partial<Pick<ViewProps, 'activity'>>) {
  const [savingKey, setSavingKey] = useState<'capture' | typeof rows[number]['kind'] | null>(null);
  const pendingCapture = useRef(false);
  const [saveError, setSaveError] = useState<'capture' | null>(null);
  const canManage = native && !snapshot.storageError;
  const options = useClipboardOptions(canManage, activity);
  const canCapture = canManage && snapshot.capabilities.clipboardWrite;
  const enabled = snapshot.clipboardCaptureEnabled;
  const types = snapshot.clipboardRecordingTypes;
  const storageUnavailable = Boolean(snapshot.storageError);
  const captureStatus = !canCapture ? (storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')
    : !enabled ? null : Object.values(types).some(Boolean) ? null : 'clipboardNoTypes';

  async function saveRecording(next: boolean) {
    if (pendingCapture.current) return;
    pendingCapture.current = true;
    setSavingKey('capture');
    setSaveError(null);
    try { await invoke('clipboard_capture_set', { enabled: next }); }
    catch { setSaveError('capture'); }
    finally { pendingCapture.current = false; setSavingKey(null); }
  }

  async function saveCapture(kind: typeof rows[number]['kind'], nextEnabled: boolean) {
    if (pendingCapture.current) return;
    pendingCapture.current = true;
    setSavingKey(kind);
    setSaveError(null);
    try { await invoke('clipboard_recording_type_set', { kind, enabled: nextEnabled }); }
    catch { setSaveError('capture'); }
    finally { pendingCapture.current = false; setSavingKey(null); }
  }

  return <div className="clipboard-settings">
    {options.loadError && <div className="clipboard-load-error" role="alert"><span>{t('clipboardSettingsLoadFailed')}</span>
      <button type="button" className="settings-action" onClick={options.retry}>{t('retry')}</button></div>}
    <section aria-labelledby="clipboard-capture-heading">
      <div className="settings-section-heading clipboard-section-heading" data-setting-key="clipboard.captureEnabled">
        <h2 id="clipboard-capture-heading">{t('capture')}</h2>
        <input
          className="settings-checkbox"
          id="clipboard-capture-enabled"
          type="checkbox"
          aria-label={t('clipboardRecordingEnabled')}
          checked={enabled}
          disabled={!canCapture}
          aria-disabled={savingKey === 'capture' || undefined}
          onChange={(event) => { if (!pendingCapture.current) void saveRecording(event.target.checked); }}
        />
      </div>
      <div className="clipboard-capture-cards" data-dimmed={(!canCapture || !enabled) || undefined}>
        <div className="settings-group">
          <div className="clipboard-recording-types" role="group" aria-label={t('clipboardRecordingTypes')}>
            {rows.map(({ kind, label, settingKey }) => <div className="settings-search-row" key={kind} data-setting-key={settingKey}>
              <SettingsField
                label={t(label)}
                labelId={`clipboard-type-${kind}-label`}
                t={t}
              >
                <input
                  className="settings-checkbox"
                  id={`clipboard-type-${kind}`}
                  type="checkbox"
                  aria-labelledby={`clipboard-type-${kind}-label`}
                  checked={types[kind]}
                  disabled={!canCapture || !enabled}
                  aria-disabled={savingKey === kind || undefined}
                  onChange={(event) => { if (!pendingCapture.current) void saveCapture(kind, event.target.checked); }}
                />
              </SettingsField>
            </div>)}
          </div>
          {captureStatus && <p className="clipboard-setting-note" role="status">{t(captureStatus)}</p>}
          {saveError === 'capture' && <p className="clipboard-setting-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
        </div>
        <div className="settings-group">
          <ClipboardCaptureSizeLimits t={t} state={options} available={canCapture && enabled} locale={resolveLanguage(snapshot.locale)} />
        </div>
      </div>
    </section>

    <ClipboardReuseSettings
      t={t}
      state={options}
      available={canManage}
      platformAvailable={canCapture}
      soundFeedbackAvailable={snapshot.capabilities.soundFeedback}
      storageUnavailable={storageUnavailable}
      locale={resolveLanguage(snapshot.locale)}
      windowPositionMode={snapshot.windowPositionMode ?? 'mouse'}
      recordsOpenFocus={snapshot.clipboardControls.recordsOpenFocus ?? 'search'}
      imageHeight={normalizeClipboardImageHeight(snapshot.clipboardControls.imageHeight)}
      search={snapshot.clipboardControls.search ?? defaultClipboardSearch}
      initialHoverPreviewEnabled={snapshot.clipboardControls.hoverPreviewEnabled}
      command={command}
    />
  </div>;
}
