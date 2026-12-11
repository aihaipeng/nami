import { useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import { resolveLanguage } from '../shared/i18n';
import { defaultClipboardSearch } from '../shared/clipboardSearch';
import { normalizeClipboardImageHeight } from '../shared/clipboardShortcuts';
import { ClipboardCaptureSizeLimits, ClipboardReuseSettings, useClipboardOptions } from './ClipboardOptions';
import { SettingsField } from './SettingsField';
import { useSettingsToast } from './SettingsToast';

const rows = [
  { kind: 'text', label: 'text', subtitle: 'clipboardCaptureTextSubtitle', settingKey: 'clipboard.typeText' },
  { kind: 'image', label: 'clipboardImages', subtitle: 'clipboardCaptureImageSubtitle', settingKey: 'clipboard.typeImage' },
  { kind: 'files', label: 'clipboardFiles', subtitle: 'clipboardCaptureFilesSubtitle', settingKey: 'clipboard.typeFiles' },
] as const;

export function ClipboardSettings({ t, snapshot, command, native, activity }: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & Partial<Pick<ViewProps, 'activity'>>) {
  const toast = useSettingsToast();
  const [savingKey, setSavingKey] = useState<'capture' | 'autoImageOcr' | typeof rows[number]['kind'] | null>(null);
  const pendingCapture = useRef(false);
  const canManage = native && !snapshot.storageError;
  const options = useClipboardOptions(canManage, activity);
  const canCapture = canManage && snapshot.capabilities.clipboardWrite;
  const canImageOcr = canManage && snapshot.capabilities.imageOcr;
  const enabled = snapshot.clipboardCaptureEnabled;
  const types = snapshot.clipboardRecordingTypes;
  const autoImageOcr = options.options?.autoImageOcr ?? snapshot.clipboardControls.autoImageOcr ?? true;
  const storageUnavailable = Boolean(snapshot.storageError);

  async function saveRecording(next: boolean) {
    if (pendingCapture.current) return;
    pendingCapture.current = true;
    setSavingKey('capture');
    try { await invoke('clipboard_capture_set', { enabled: next }); }
    catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { pendingCapture.current = false; setSavingKey(null); }
  }

  async function saveCapture(kind: typeof rows[number]['kind'], nextEnabled: boolean) {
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

  return <div className="clipboard-settings">
    {options.loadError && <div className="clipboard-load-error" role="alert"><span>{t('clipboardSettingsLoadFailed')}</span>
      <button type="button" className="settings-action" onClick={options.retry}>{t('retry')}</button></div>}
    <section aria-labelledby="clipboard-capture-heading">
      <div className="settings-section-heading clipboard-section-heading" data-setting-key="clipboard.captureEnabled">
        <h2 id="clipboard-capture-heading">{t('capture')}</h2>
        {canCapture ? (
          <input
            className="settings-checkbox"
            id="clipboard-capture-enabled"
            type="checkbox"
            aria-label={t('clipboardRecordingEnabled')}
            checked={enabled}
            aria-disabled={savingKey === 'capture' || undefined}
            onChange={(event) => { if (!pendingCapture.current) void saveRecording(event.target.checked); }}
          />
        ) : (
          <span className="settings-badge">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</span>
        )}
      </div>
      <div className="clipboard-capture-cards">
        <div className="settings-group" data-dimmed={(!canCapture || !enabled) || undefined}>
          <div className="clipboard-recording-types" role="group" aria-label={t('clipboardRecordingTypes')}>
            {rows.map(({ kind, label, subtitle, settingKey }) => <div className="settings-search-row" key={kind} data-setting-key={settingKey}>
              <SettingsField
                label={t(label)}
                subtitle={t(subtitle)}
                labelId={`clipboard-type-${kind}-label`}
              >
                <input
                  className="settings-checkbox"
                  id={`clipboard-type-${kind}`}
                  type="checkbox"
                  aria-labelledby={`clipboard-type-${kind}-label`}
                  aria-description={t(subtitle)}
                  checked={types[kind]}
                  disabled={!canCapture}
                  aria-disabled={savingKey === kind || undefined}
                  onChange={(event) => { if (!pendingCapture.current) void saveCapture(kind, event.target.checked); }}
                />
              </SettingsField>
            </div>)}
          </div>
        </div>
        <div className="settings-group">
          <div className="settings-search-row" data-setting-key="clipboard.autoImageOcr">
            <SettingsField
              label={t('clipboardAutoImageOcr')}
              subtitle={t('clipboardAutoImageOcrHelp')}
              labelId="clipboard-auto-image-ocr-label"
              dimmed={canImageOcr && (!enabled || !types.image)}
            >
              {canImageOcr ? (
                <input
                  className="settings-checkbox"
                  id="clipboard-auto-image-ocr"
                  type="checkbox"
                  aria-labelledby="clipboard-auto-image-ocr-label"
                  aria-description={t('clipboardAutoImageOcrHelp')}
                  checked={autoImageOcr}
                  aria-disabled={savingKey === 'autoImageOcr' || undefined}
                  onChange={(event) => { if (!pendingCapture.current) void saveAutoImageOcr(event.target.checked); }}
                />
              ) : (
                <span className="settings-badge">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</span>
              )}
            </SettingsField>
          </div>
          <ClipboardCaptureSizeLimits t={t} state={options} available={canCapture} />
        </div>
      </div>
    </section>

    <ClipboardReuseSettings
      t={t}
      state={options}
      available={canManage}
      platformAvailable={canCapture}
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
