import { useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import { resolveLanguage } from '../shared/i18n';
import {
  ClipboardCaptureSizeLimits,
  InteractionBehaviorSettings,
  useClipboardOptions,
} from './ClipboardOptions';
import { SettingsField, SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';

const captureTypeRows = [
  { kind: 'text', id: 'clipboard-type-text', label: 'text', settingKey: 'clipboard.typeText' },
  { kind: 'image', id: 'clipboard-type-image', label: 'clipboardImages', settingKey: 'clipboard.typeImage' },
  { kind: 'files', id: 'clipboard-type-files', label: 'clipboardFiles', settingKey: 'clipboard.typeFiles' },
] as const;

export function ClipboardTabSettings({
  t,
  snapshot,
  command,
  native,
  activity,
}: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & Partial<Pick<ViewProps, 'activity'>>) {
  const toast = useSettingsToast();
  const [savingKey, setSavingKey] = useState<'resume' | 'autoImageOcr' | typeof captureTypeRows[number]['kind'] | null>(null);
  const pendingCapture = useRef(false);
  const canManage = native && !snapshot.storageError;
  const options = useClipboardOptions(canManage, activity);
  const canCapture = canManage && snapshot.capabilities.clipboardWrite;
  const canImageOcr = canManage && snapshot.capabilities.imageOcr;
  const types = snapshot.clipboardRecordingTypes;
  const ocrTypeEnabled = types.image || types.files;
  const autoImageOcr = options.options?.autoImageOcr ?? snapshot.clipboardControls.autoImageOcr ?? false;
  const storageUnavailable = Boolean(snapshot.storageError);
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');
  const needsAccessibilityPermission = snapshot.capabilities.accessibilityPermission && !snapshot.accessibility;

  async function resumeRecording() {
    if (pendingCapture.current) return;
    pendingCapture.current = true;
    setSavingKey('resume');
    try { await invoke('clipboard_capture_set', { enabled: true }); }
    catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { pendingCapture.current = false; setSavingKey(null); }
  }

  async function saveCapture(kind: typeof captureTypeRows[number]['kind'], nextEnabled: boolean) {
    if (pendingCapture.current) return;
    pendingCapture.current = true;
    setSavingKey(kind);
    try { await invoke('clipboard_recording_type_set', { kind, enabled: nextEnabled }); }
    catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { pendingCapture.current = false; setSavingKey(null); }
  }

  async function saveAutoImageOcr(nextEnabled: boolean) {
    if (pendingCapture.current) return;
    pendingCapture.current = true;
    setSavingKey('autoImageOcr');
    try {
      await invoke('clipboard_auto_image_ocr_set', { enabled: nextEnabled });
      options.setOptions((previous) => previous && { ...previous, autoImageOcr: nextEnabled });
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
    } finally {
      pendingCapture.current = false;
      setSavingKey(null);
    }
  }

  return <div className="settings-sections clipboard-settings">
    {canCapture && !snapshot.clipboardCaptureEnabled && <SettingsWarningBanner
      role="status"
      standalone
      message={t('clipboardRecordingPausedBanner')}
      action={<button
        type="button"
        className="settings-action"
        disabled={savingKey === 'resume'}
        onClick={() => void resumeRecording()}
      >
        {t('clipboardResumeRecording')}
      </button>}
    />}

    {options.loadError && <SettingsWarningBanner
      role="alert"
      standalone
      message={t('clipboardSettingsLoadFailed')}
      action={<button type="button" className="settings-action" onClick={options.retry}>{t('retry')}</button>}
    />}

    <InteractionBehaviorSettings
      t={t}
      state={options}
      available={canManage}
      platformAvailable={canCapture}
      storageUnavailable={storageUnavailable}
      locale={resolveLanguage(snapshot.locale)}
      windowPositionMode={snapshot.windowPositionMode ?? 'mouse'}
      recordsOpenFocus={snapshot.clipboardControls.recordsOpenFocus ?? 'search'}
      initialHoverPreviewEnabled={snapshot.clipboardControls.hoverPreviewEnabled}
      command={command}
      needsAccessibilityPermission={needsAccessibilityPermission}
      native={native}
      afterWindowSection={<section aria-labelledby="clipboard-capture-rules-heading">
        <div className="settings-section-heading clipboard-section-heading">
          <h2 id="clipboard-capture-rules-heading">{t('settingsCaptureLimitsHeading')}</h2>
        </div>
        <div className="settings-group">
          <div className="settings-search-row" data-setting-key="clipboard.recordingTypes">
            <SettingsField
              label={t('clipboardRecordingTypes')}
              dimmed={!canCapture}
            >
              {canCapture ? (
                <div className="settings-inline-checks" role="group" aria-label={t('clipboardRecordingTypes')}>
                  {captureTypeRows.map(({ kind, id, label }) => {
                    const checked = types[kind];
                    return <label key={kind} className="settings-inline-check-item" htmlFor={id} data-kind={kind}>
                      <input
                        id={id}
                        type="checkbox"
                        className="settings-sv-check"
                        checked={checked}
                        aria-disabled={savingKey === kind || undefined}
                        onChange={(event) => { if (!pendingCapture.current) void saveCapture(kind, event.target.checked); }}
                      />
                      <span>{t(label)}</span>
                    </label>;
                  })}
                </div>
              ) : (
                <span className="settings-badge">{unavailableLabel}</span>
              )}
            </SettingsField>
          </div>

          {canCapture && !types.text && !types.image && !types.files && (
            <SettingsWarningBanner role="status" message={t('clipboardNoTypes')} />
          )}

          <div className="settings-search-row" data-setting-key="clipboard.autoImageOcr">
            <SettingsField
              htmlFor={canImageOcr ? 'clipboard-auto-image-ocr' : undefined}
              label={t('clipboardAutoImageOcr')}
              help={t('clipboardAutoImageOcrHelp')}
              dimmed={!canImageOcr || !ocrTypeEnabled}
            >
              {canImageOcr ? (
                <input
                  className="settings-checkbox"
                  id="clipboard-auto-image-ocr"
                  type="checkbox"
                  checked={autoImageOcr}
                  disabled={!ocrTypeEnabled}
                  aria-disabled={savingKey === 'autoImageOcr' || undefined}
                  onChange={(event) => { if (!pendingCapture.current) void saveAutoImageOcr(event.target.checked); }}
                />
              ) : (
                <span className="settings-badge">{unavailableLabel}</span>
              )}
            </SettingsField>
          </div>

          <ClipboardCaptureSizeLimits
            t={t}
            state={options}
            available={canCapture}
            unavailableLabel={unavailableLabel}
            textDimmed={!types.text}
            imageDimmed={!types.image}
          />
        </div>
      </section>}
    />
  </div>;
}
