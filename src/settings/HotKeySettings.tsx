import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import { hasGlobalShortcuts, translationShortcutEnabled } from '../shared/contracts';
import { formatShortcutErrorList, isBindingInShortcutErrors, shortcutTitles } from '../shared/shortcuts';
import { SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import {
  ShortcutCapture,
  ShortcutRow,
  useGlobalShortcutRecorder,
  type TranslationGlobalAction,
} from './ShortcutCapture';

export function shortcutFailureMessageKey(
  hasItems: boolean,
  showInMenuBar: boolean,
  macos: boolean,
) {
  if (!showInMenuBar) {
    return hasItems ? 'shortcutFailedWithItemsNoMenuBar' : 'shortcutFailedNoMenuBar';
  }
  if (!macos) {
    return hasItems ? 'shortcutFailedWithItemsTray' : 'shortcutFailedTray';
  }
  return hasItems ? 'shortcutFailedWithItems' : 'shortcutFailed';
}

export function formatShortcutErrorMessage(
  errors: readonly string[],
  showInMenuBar: boolean,
  macos: boolean,
  t: ViewProps['t'],
): string {
  if (errors.length === 0) return '';
  const items = formatShortcutErrorList(errors, macos, t);
  const key = shortcutFailureMessageKey(items.length > 0, showInMenuBar, macos);
  return items.length > 0 ? t(key).replace('{items}', items) : t(key);
}

export function GlobalShortcutsSection({
  t,
  snapshot,
  native,
}: Pick<ViewProps, 't' | 'snapshot' | 'native'>) {
  const recorder = useGlobalShortcutRecorder({ snapshot, native, t });
  const toast = useSettingsToast();
  const [enablingShortcuts, setEnablingShortcuts] = useState(false);
  const preferences = snapshot.translationPreferences;
  const canUseQuickTranslateShortcut = hasGlobalShortcuts(snapshot.capabilities);
  const canUseScreenshotTranslation = snapshot.capabilities.screenshotTranslation;
  const { macos, canRecordClipboard } = recorder;
  const shortcutsDisabled = snapshot.shortcutsDisabled;

  useEffect(() => {
    if (shortcutsDisabled && recorder.recording) {
      recorder.setRecording(null);
    }
  }, [shortcutsDisabled, recorder]);

  async function enableShortcuts() {
    if (!native || enablingShortcuts) return;
    setEnablingShortcuts(true);
    try {
      await invoke('shortcuts_disabled_set', { disabled: false });
    } catch {
      toast.error(t('shortcutsDisabledSaveFailed'));
    } finally {
      setEnablingShortcuts(false);
    }
  }

  const hasShortcutErrors = !shortcutsDisabled && snapshot.shortcutErrors.length > 0;
  const shortcutErrorMessage = formatShortcutErrorMessage(
    snapshot.shortcutErrors,
    snapshot.showInMenuBar,
    macos,
    t,
  );

  function translationGlobalRow(action: TranslationGlobalAction, supported: boolean) {
    const title = t(shortcutTitles[action]);
    const unavailable = snapshot.storageError
      ? t('storageUnavailable')
      : supported
        ? undefined
        : t('platformUnavailable');
    const active = translationShortcutEnabled(preferences, action);
    const inactive = !unavailable && !active;
    const dimmed = inactive || (!unavailable && shortcutsDisabled);
    const binding = preferences.shortcuts[action];
    const hasRowConflict = hasShortcutErrors && !unavailable && !dimmed && isBindingInShortcutErrors(binding, snapshot.shortcutErrors);
    return <div className="settings-search-row" key={action} data-setting-key={`shortcuts.${action}`}>
      <ShortcutRow
        title={title}
        subtitle={inactive ? t('shortcutDisabledInTranslation') : undefined}
        conflict={hasRowConflict}
        conflictText={t('shortcutRowConflictHint')}
        label={t('shortcutActionAriaLabel').replace('{action}', title)}
        binding={binding}
        macos={macos}
        unavailable={unavailable}
        dimmed={dimmed}
        recording={recorder.recording?.domain === 'translation' && recorder.recording.action === action}
        saving={recorder.savingTranslation === action}
        onToggle={() => recorder.toggleRecorder({ domain: 'translation', action })}
        onClear={() => void recorder.saveTranslation(action, null)}
        t={t}
      />
    </div>;
  }

  return <section aria-labelledby="global-shortcuts-heading">
    <div className="settings-section-heading">
      <h2 id="global-shortcuts-heading">{t('shortcutsPage')}</h2>
    </div>

    {shortcutsDisabled && <SettingsWarningBanner
      role="status"
      standalone
      message={t('shortcutsDisabledBanner')}
      action={<button
        type="button"
        className="settings-action"
        disabled={enablingShortcuts}
        onClick={() => void enableShortcuts()}
      >
        {t('shortcutsEnableAction')}
      </button>}
    />}

    {hasShortcutErrors && <SettingsWarningBanner role="alert" message={shortcutErrorMessage} standalone />}

    <div className="settings-group hotkey-group" role="group" aria-labelledby="global-shortcuts-heading">
      <div className="settings-search-row" data-setting-key="shortcuts.globalClipboard">
        <ShortcutRow
          title={t('clipboardOpenHistory')}
          conflict={hasShortcutErrors && canRecordClipboard && isBindingInShortcutErrors(snapshot.clipboardBinding, snapshot.shortcutErrors)}
          conflictText={t('shortcutRowConflictHint')}
          label={t('shortcutActionAriaLabel').replace('{action}', t('clipboardOpenHistory'))}
          unavailable={canRecordClipboard ? undefined : t(snapshot.storageError ? 'storageUnavailable' : 'platformUnavailable')}
          dimmed={canRecordClipboard && shortcutsDisabled}
          binding={snapshot.clipboardBinding}
          macos={macos}
          recording={recorder.recording?.domain === 'clipboard'}
          saving={recorder.savingClipboard}
          onToggle={() => recorder.toggleRecorder({ domain: 'clipboard' })}
          onClear={() => void recorder.saveClipboard(null)}
          t={t}
        />
      </div>
      {translationGlobalRow('openTranslation', canUseQuickTranslateShortcut)}
      {translationGlobalRow('screenshotTranslation', canUseScreenshotTranslation)}
    </div>

    {recorder.recording && recorder.canCapture && <ShortcutCapture onCancel={() => recorder.setRecording(null)} onCommit={recorder.commitRecording} />}
  </section>;
}
