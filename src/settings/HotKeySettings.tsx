import type { ViewProps } from '../App';
import { translationShortcutEnabled } from '../shared/contracts';
import { formatShortcutErrorList, shortcutTitles } from '../shared/shortcuts';
import { SettingsWarningBanner } from './SettingsField';
import {
  ShortcutCapture,
  ShortcutRow,
  useGlobalShortcutRecorder,
  type TranslationGlobalAction,
} from './ShortcutCapture';

export function formatShortcutErrorMessage(
  errors: readonly string[],
  showInMenuBar: boolean,
  macos: boolean,
  t: ViewProps['t'],
): string {
  if (errors.length === 0) return '';
  const items = formatShortcutErrorList(errors, macos, t);
  if (items.length > 0) {
    return t(showInMenuBar ? 'shortcutFailedWithItems' : 'shortcutFailedWithItemsNoMenuBar')
      .replace('{items}', items);
  }
  return t(showInMenuBar ? 'shortcutFailed' : 'shortcutFailedNoMenuBar');
}

export function GlobalShortcutsSection({
  t,
  snapshot,
  native,
}: Pick<ViewProps, 't' | 'snapshot' | 'native'>) {
  const recorder = useGlobalShortcutRecorder({ snapshot, native, t });
  const preferences = snapshot.translationPreferences;
  const canUseSelection = snapshot.capabilities.selection;
  const canUseScreenshotTranslation = snapshot.capabilities.screenshotTranslation;
  const { macos, canRecordClipboard } = recorder;

  const hasShortcutErrors = snapshot.shortcutErrors.length > 0;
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
    const dimmed = !unavailable && !active;
    return <div className="settings-search-row" key={action} data-setting-key={`shortcuts.${action}`}>
      <ShortcutRow
        title={title}
        subtitle={dimmed ? t('shortcutDisabledInTranslation') : undefined}
        label={t('shortcutActionAriaLabel').replace('{action}', title)}
        binding={preferences.shortcuts[action]}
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

    {hasShortcutErrors && <SettingsWarningBanner role="alert" message={shortcutErrorMessage} standalone />}

    <div className="settings-group hotkey-group" role="group" aria-labelledby="global-shortcuts-heading">
      <div className="settings-search-row" data-setting-key="shortcuts.globalClipboard">
        <ShortcutRow
          title={t('clipboardOpenHistory')}
          label={t('shortcutActionAriaLabel').replace('{action}', t('clipboardOpenHistory'))}
          unavailable={canRecordClipboard ? undefined : t(snapshot.storageError ? 'storageUnavailable' : 'platformUnavailable')}
          binding={snapshot.clipboardBinding}
          macos={macos}
          recording={recorder.recording?.domain === 'clipboard'}
          saving={recorder.savingClipboard}
          onToggle={() => recorder.toggleRecorder({ domain: 'clipboard' })}
          onClear={() => void recorder.saveClipboard(null)}
          t={t}
        />
      </div>
      {translationGlobalRow('openTranslation', canUseSelection)}
      {translationGlobalRow('screenshotTranslation', canUseScreenshotTranslation)}
    </div>

    {recorder.recording && recorder.canCapture && <ShortcutCapture onCancel={() => recorder.setRecording(null)} onCommit={recorder.commitRecording} />}
  </section>;
}
