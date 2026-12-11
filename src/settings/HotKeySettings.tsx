import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import {
  clipboardShortcutAvailable,
  clipboardShortcutLabels,
  defaultClipboardShortcuts,
} from '../shared/clipboardShortcuts';
import { translationShortcutEnabled } from '../shared/contracts';
import { defaultClipboardBinding, defaultTranslationShortcuts, formatShortcutErrorList, keycapLabels, sameBinding, shortcutTitles, type KeyBinding } from '../shared/shortcuts';
import { SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import { ReadOnlyShortcutRow, ShortcutCapture, ShortcutRow, errorCode, shortcutMessage } from './ShortcutCapture';

type TranslationGlobalAction = 'openTranslation' | 'screenshotTranslation';
type Recorder = { domain: 'clipboard' } | { domain: 'translation'; action: TranslationGlobalAction };

function equalBinding(left: KeyBinding | null | undefined, right: KeyBinding | null | undefined): boolean {
  if (!left && !right) return true;
  if (!left || !right) return false;
  return sameBinding(left, right);
}

function formatShortcutErrorMessage(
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

export function HotKeySettings({ t, snapshot, native }: Pick<ViewProps, 't' | 'snapshot' | 'native'>) {
  const toast = useSettingsToast();
  const [recording, setRecording] = useState<Recorder | null>(null);
  const [restoringGlobal, setRestoringGlobal] = useState(false);
  const [savingClipboard, setSavingClipboard] = useState(false);
  const [savingTranslation, setSavingTranslation] = useState<TranslationGlobalAction | null>(null);
  const pendingClipboard = useRef(false);
  const pendingTranslation = useRef(false);
  const preferences = snapshot.translationPreferences;
  const canManageClipboard = native && !snapshot.storageError;
  const canRecordClipboard = canManageClipboard && snapshot.capabilities.selection;
  const canUseSelection = snapshot.capabilities.selection;
  const canUseScreenshotTranslation = snapshot.capabilities.screenshotTranslation;
  const primaryModifier = snapshot.capabilities.primaryModifier;
  const macos = snapshot.capabilities.platform === 'macos';
  const primaryModSymbol = primaryModifier === 'meta' ? '⌘' : 'Ctrl';
  const fixedWindowDefaults = defaultTranslationShortcuts(primaryModifier);
  const fixedClipboardDefaults = defaultClipboardShortcuts(primaryModifier);
  const keyLabels = (binding: KeyBinding) => keycapLabels(binding, macos, t);
  const enterKeys = keyLabels({ code: 'Enter', modifiers: [] });
  const copyKeys = [primaryModSymbol, 'C'] as const;
  const platformUnavailable = (supported: boolean) => (native && !supported ? t('platformUnavailable') : undefined);
  const recordUnavailable = (action: 'pastePlain' | 'translate' | 'pin' | 'favorite' | 'delete') => {
    if (snapshot.storageError) return t('storageUnavailable');
    if (canManageClipboard && clipboardShortcutAvailable(snapshot, native, action)) return undefined;
    return t('platformUnavailable');
  };
  const globalIsDefault = equalBinding(snapshot.clipboardBinding, defaultClipboardBinding)
    && equalBinding(preferences.shortcuts.openTranslation, fixedWindowDefaults.openTranslation)
    && equalBinding(preferences.shortcuts.screenshotTranslation, fixedWindowDefaults.screenshotTranslation);
  const hasShortcutErrors = snapshot.shortcutErrors.length > 0;
  const shortcutErrorMessage = formatShortcutErrorMessage(
    snapshot.shortcutErrors,
    snapshot.showInMenuBar,
    macos,
    t,
  );

  useEffect(() => { setRecording(null); }, [snapshot.locale]);

  async function saveClipboard(binding: KeyBinding | null) {
    if (pendingClipboard.current) return;
    pendingClipboard.current = true;
    setRecording(null);
    setSavingClipboard(true);
    try {
      await invoke('clipboard_shortcut_set', { binding });
    } catch (error) {
      toast.error(shortcutMessage(errorCode(error), t));
    } finally {
      pendingClipboard.current = false;
      setSavingClipboard(false);
    }
  }

  async function saveTranslation(action: TranslationGlobalAction, binding: KeyBinding | null) {
    if (pendingTranslation.current) return;
    pendingTranslation.current = true;
    setRecording(null);
    setSavingTranslation(action);
    try { await invoke('translation_shortcut_set', { action, binding }); }
    catch (error) { toast.error(shortcutMessage(errorCode(error), t)); }
    finally {
      pendingTranslation.current = false;
      setSavingTranslation(null);
    }
  }

  async function restoreGlobal() {
    if (restoringGlobal || pendingClipboard.current || pendingTranslation.current || globalIsDefault) return;
    setRecording(null);
    setRestoringGlobal(true);
    try { await invoke('translation_shortcuts_restore', { group: 'global' }); }
    catch (error) { toast.error(shortcutMessage(errorCode(error), t)); }
    finally { setRestoringGlobal(false); }
  }

  function toggleRecorder(next: Recorder) {
    setRecording((current) => {
      if (!current) return next;
      if (current.domain === 'clipboard' && next.domain === 'clipboard') return null;
      if (current.domain === 'translation' && next.domain === 'translation' && current.action === next.action) return null;
      return next;
    });
  }

  function translationGlobalRow(action: TranslationGlobalAction, supported: boolean) {
    const title = t(shortcutTitles[action]);
    const unavailable = snapshot.storageError
      ? t('storageUnavailable')
      : supported
        ? undefined
        : t('platformUnavailable');
    const active = translationShortcutEnabled(preferences, action);
    return <div className="settings-search-row" key={action} data-setting-key={`shortcuts.${action}`}>
      <ShortcutRow
        title={title}
        label={t('shortcutActionAriaLabel').replace('{action}', title)}
        binding={preferences.shortcuts[action]}
        macos={macos}
        unavailable={unavailable}
        dimmed={!unavailable && !active}
        recording={recording?.domain === 'translation' && recording.action === action}
        saving={savingTranslation === action}
        onToggle={() => toggleRecorder({ domain: 'translation', action })}
        onClear={() => void saveTranslation(action, null)}
        t={t}
      />
    </div>;
  }

  function readOnlyRow(settingKey: string, title: string, chords: readonly (readonly string[])[], unavailable?: string, dimmed?: boolean) {
    return <div className="settings-search-row" key={settingKey} data-setting-key={settingKey}>
      <ReadOnlyShortcutRow title={title} chords={chords} unavailable={unavailable} dimmed={dimmed} />
    </div>;
  }

  const canCapture = recording?.domain === 'translation' ? native : canRecordClipboard;

  function commitRecording(binding: KeyBinding) {
    if (recording?.domain === 'translation') return saveTranslation(recording.action, binding);
    if (recording?.domain === 'clipboard') return saveClipboard(binding);
  }

  const quickDimmed = !preferences.quickTranslateEnabled;

  return <div className="settings-sections hotkey-settings">
    {hasShortcutErrors && <SettingsWarningBanner role="alert" message={shortcutErrorMessage} standalone />}

    <section aria-labelledby="global-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="global-shortcuts-heading">{t('hotkeyGroupGlobal')}</h2>
        {canRecordClipboard && <button
          type="button"
          className="settings-action settings-section-reset"
          aria-label={t('restoreDefaultHotKeys')}
          disabled={restoringGlobal || globalIsDefault}
          onClick={() => void restoreGlobal()}
        >
          {t('settingsResetSection')}
        </button>}
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="global-shortcuts-heading">
        <div className="settings-search-row" data-setting-key="shortcuts.globalClipboard">
          <ShortcutRow
            title={t('clipboardOpenHistory')}
            label={t('shortcutActionAriaLabel').replace('{action}', t('clipboardOpenHistory'))}
            unavailable={canRecordClipboard ? undefined : t(snapshot.storageError ? 'storageUnavailable' : 'platformUnavailable')}
            binding={snapshot.clipboardBinding}
            macos={macos}
            recording={recording?.domain === 'clipboard'}
            saving={savingClipboard}
            onToggle={() => toggleRecorder({ domain: 'clipboard' })}
            onClear={() => void saveClipboard(null)}
            t={t}
          />
        </div>
        {translationGlobalRow('openTranslation', canUseSelection)}
        {translationGlobalRow('screenshotTranslation', canUseScreenshotTranslation)}
      </div>
    </section>

    <section aria-labelledby="window-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="window-shortcuts-heading">{t('hotkeyGroupWindow')}</h2>
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="window-shortcuts-heading">
        {readOnlyRow('shortcuts.closeWindow', t('hideWindow'), [['Esc']])}
        {readOnlyRow('shortcuts.focusSearch', t(shortcutTitles.focusSearch), [keyLabels(fixedWindowDefaults.focusSearch!)])}
        {readOnlyRow('shortcuts.switchItem', t('switchItem'), [['↑'], ['↓']])}
        {readOnlyRow('shortcuts.pin', t(shortcutTitles.pin), [keyLabels(fixedWindowDefaults.pin!)])}
        {readOnlyRow('shortcuts.showShortcuts', t(shortcutTitles.showShortcuts), [keyLabels(fixedWindowDefaults.showShortcuts!)])}
        {readOnlyRow('shortcuts.openSettings', t(shortcutTitles.openSettings), [keyLabels(fixedWindowDefaults.openSettings!)])}
      </div>
    </section>

    <section aria-labelledby="clipboard-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="clipboard-shortcuts-heading">{t('clipboard')}</h2>
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="clipboard-shortcuts-heading">
        {readOnlyRow('shortcuts.pastePlain', t(clipboardShortcutLabels.pastePlain), [keyLabels(fixedClipboardDefaults.pastePlain.binding)],
          recordUnavailable('pastePlain'))}
        {readOnlyRow('shortcuts.translate', t(clipboardShortcutLabels.translate), [keyLabels(fixedClipboardDefaults.translate.binding)],
          recordUnavailable('translate'))}
        {readOnlyRow('shortcuts.pinRecord', t(clipboardShortcutLabels.pin), [keyLabels(fixedClipboardDefaults.pin.binding)],
          recordUnavailable('pin'))}
        {readOnlyRow('shortcuts.favorite', t(clipboardShortcutLabels.favorite), [keyLabels(fixedClipboardDefaults.favorite.binding)],
          recordUnavailable('favorite'))}
        {readOnlyRow('shortcuts.delete', t(clipboardShortcutLabels.delete), [keyLabels(fixedClipboardDefaults.delete.binding)],
          recordUnavailable('delete'))}
        {readOnlyRow('shortcuts.clipboardPaste', t('clipboardMenuPaste'), [enterKeys],
          platformUnavailable(snapshot.capabilities.autoPaste))}
        {readOnlyRow('shortcuts.clipboardCopy', t('copy'), [copyKeys],
          platformUnavailable(snapshot.capabilities.clipboardWrite))}
        {macos && readOnlyRow('shortcuts.quickPaste', t('clipboardQuickPaste').replace('{count}', '10'), [[primaryModSymbol, '1-0']],
          platformUnavailable(snapshot.capabilities.autoPaste))}
        {readOnlyRow('shortcuts.preview', t(clipboardShortcutLabels.preview), [keyLabels(fixedClipboardDefaults.preview.binding)])}
        {readOnlyRow('shortcuts.openTarget', t(clipboardShortcutLabels.openTarget), [keyLabels(fixedClipboardDefaults.openTarget.binding)],
          platformUnavailable(snapshot.capabilities.clipboardOpenTarget))}
        {readOnlyRow('shortcuts.note', t(clipboardShortcutLabels.note), [keyLabels(fixedClipboardDefaults.note.binding)])}
        {readOnlyRow('shortcuts.openFilterMenu', t('openFilterMenu'), [['Tab']])}
        {readOnlyRow('shortcuts.switchCategory', t('switchCategory'), [['←'], ['→']])}
      </div>
    </section>

    <section aria-labelledby="quick-translate-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="quick-translate-shortcuts-heading">{t('quickTranslate')}</h2>
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="quick-translate-shortcuts-heading">
        {readOnlyRow('shortcuts.quickTranslatePaste', t('clipboardMenuPaste'), [enterKeys],
          platformUnavailable(snapshot.capabilities.autoPaste && snapshot.capabilities.clipboardWrite), quickDimmed)}
        {readOnlyRow('shortcuts.quickTranslateCopy', t('copy'), [copyKeys],
          platformUnavailable(snapshot.capabilities.clipboardWrite), quickDimmed)}
        {readOnlyRow('shortcuts.switchTranslationService', t('switchTranslationService'), [keyLabels({ code: 'Tab', modifiers: ['shift'] })], undefined, quickDimmed)}
        {readOnlyRow('shortcuts.switchLanguage', t('switchLanguage'), [keyLabels({ code: 'Tab', modifiers: [] })], undefined, quickDimmed)}
      </div>
    </section>

    {recording && canCapture && <ShortcutCapture onCancel={() => setRecording(null)} onCommit={commitRecording} />}
  </div>;
}
