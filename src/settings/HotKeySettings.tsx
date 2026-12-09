import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import {
  clipboardPanelShortcuts,
  clipboardShortcutAvailable,
  clipboardShortcutLabels,
  customizableClipboardRecordActions,
  defaultClipboardShortcuts,
  type CustomizableClipboardRecordAction,
} from '../shared/clipboardShortcuts';
import { translationShortcutEnabled } from '../shared/contracts';
import { defaultTranslationShortcuts, keycapLabels, shortcutTitles, type KeyBinding } from '../shared/shortcuts';
import { SettingsDialog } from './SettingsDialog';
import { ReadOnlyShortcutRow, ShortcutCapture, ShortcutRow, errorCode, shortcutMessage } from './ShortcutCapture';

type ClipboardAction = 'global' | CustomizableClipboardRecordAction;
type TranslationGlobalAction = 'openTranslation' | 'screenshotTranslation';
type ShortcutRestoreGroup = 'global' | 'records';
type Recorder = { domain: 'clipboard'; action: ClipboardAction } | { domain: 'translation'; action: TranslationGlobalAction };

const recordSettingKeys: Record<CustomizableClipboardRecordAction, string> = {
  pastePlain: 'shortcuts.pastePlain',
  translate: 'shortcuts.translate',
  pin: 'shortcuts.pinRecord',
  favorite: 'shortcuts.favorite',
  delete: 'shortcuts.delete',
};

export function HotKeySettings({ t, snapshot, native }: Pick<ViewProps, 't' | 'snapshot' | 'native'>) {
  const [recording, setRecording] = useState<Recorder | null>(null);
  const [shortcutError, setShortcutError] = useState<string | null>(null);
  const [restoringGroup, setRestoringGroup] = useState<ShortcutRestoreGroup | null>(null);
  const [savingAction, setSavingAction] = useState<ClipboardAction | null>(null);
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
  const clipboardShortcuts = clipboardPanelShortcuts(snapshot);
  const fixedWindowDefaults = defaultTranslationShortcuts(primaryModifier);
  const fixedClipboardDefaults = defaultClipboardShortcuts(primaryModifier);
  const keyLabels = (binding: KeyBinding) => keycapLabels(binding, macos, t);
  const enterKeys = keyLabels({ code: 'Enter', modifiers: [] });
  const copyKeys = [primaryModSymbol, 'C'] as const;
  const platformUnavailable = (supported: boolean) => (native && !supported ? t('platformUnavailable') : undefined);

  useEffect(() => { setRecording(null); setShortcutError(null); }, [snapshot.locale]);

  async function saveClipboard(action: ClipboardAction, change: { binding: KeyBinding | null } | { enabled: boolean }) {
    if (pendingClipboard.current) return;
    pendingClipboard.current = true;
    setRecording(null);
    setSavingAction(action);
    setShortcutError(null);
    try {
      await (action === 'global' ? invoke('clipboard_shortcut_set', change) : invoke('clipboard_record_shortcut_set', { action, ...change }));
    } catch (error) {
      setShortcutError(shortcutMessage(errorCode(error), t));
    } finally {
      pendingClipboard.current = false;
      setSavingAction(null);
    }
  }

  async function saveTranslation(action: TranslationGlobalAction, change: { binding: KeyBinding | null } | { enabled: boolean }) {
    if (pendingTranslation.current) return;
    pendingTranslation.current = true;
    setRecording(null);
    setSavingTranslation(action);
    setShortcutError(null);
    try { await invoke('translation_shortcut_set', { action, ...change }); }
    catch (error) { setShortcutError(shortcutMessage(errorCode(error), t)); }
    finally {
      pendingTranslation.current = false;
      setSavingTranslation(null);
    }
  }

  async function restore(group: ShortcutRestoreGroup) {
    if (restoringGroup || pendingClipboard.current || pendingTranslation.current) return;
    setRecording(null);
    setShortcutError(null);
    setRestoringGroup(group);
    try { await invoke('translation_shortcuts_restore', { group }); }
    catch (error) { setShortcutError(shortcutMessage(errorCode(error), t)); }
    finally { setRestoringGroup(null); }
  }

  function toggleRecorder(next: Recorder) {
    setShortcutError(null);
    setRecording((current) => current?.domain === next.domain && current.action === next.action ? null : next);
  }

  function translationGlobalRow(action: TranslationGlobalAction, supported: boolean) {
    const title = t(shortcutTitles[action]);
    const unavailable = snapshot.storageError
      ? t('storageUnavailable')
      : !supported
        ? t('platformUnavailable')
        : undefined;
    return <div className="settings-search-row" key={action} data-setting-key={`shortcuts.${action}`}>
      <ShortcutRow title={title} label={`${title} ${t('clipboardShortcutLabel')}`}
        binding={preferences.shortcuts[action]} macos={macos}
        unavailable={unavailable}
        recording={recording?.domain === 'translation' && recording.action === action} saving={savingTranslation === action}
        enabled={translationShortcutEnabled(preferences, action)}
        onEnabled={(enabled) => void saveTranslation(action, { enabled })} onToggle={() => toggleRecorder({ domain: 'translation', action })}
        onClear={() => void saveTranslation(action, { binding: null })} t={t} />
    </div>;
  }

  function clipboardRow(action: ClipboardAction, title: string, binding: KeyBinding | null, enabled: boolean, unavailable?: string, subtitle?: string, subtitleConflict?: boolean) {
    const settingKey = action === 'global' ? 'shortcuts.globalClipboard' : recordSettingKeys[action];
    return <div className="settings-search-row" key={action} data-setting-key={settingKey}>
      <ShortcutRow title={title} label={`${title} ${t('clipboardShortcutLabel')}`} subtitle={subtitle} subtitleConflict={subtitleConflict} unavailable={unavailable}
        binding={binding} macos={macos} recording={recording?.domain === 'clipboard' && recording.action === action} saving={savingAction === action}
        enabled={enabled} onEnabled={(enabled) => void saveClipboard(action, { enabled })} onToggle={() => toggleRecorder({ domain: 'clipboard', action })}
        onClear={() => void saveClipboard(action, { binding: null })} t={t} />
    </div>;
  }

  function localRow(action: CustomizableClipboardRecordAction) {
    const shortcut = clipboardShortcuts.find((entry) => entry.action === action)!;
    const hint = shortcut.globalConflict ? t('clipboardShortcutGlobalConflict') : undefined;
    return clipboardRow(action, t(clipboardShortcutLabels[action]), shortcut.binding, shortcut.enabled,
      snapshot.storageError ? t('storageUnavailable')
        : canManageClipboard && clipboardShortcutAvailable(snapshot, native, action) ? undefined : t('platformUnavailable'),
      hint, shortcut.globalConflict);
  }

  function readOnlyRow(settingKey: string, title: string, chords: readonly (readonly string[])[], unavailable?: string) {
    return <div className="settings-search-row" key={settingKey} data-setting-key={settingKey}>
      <ReadOnlyShortcutRow title={title} chords={chords} unavailable={unavailable} />
    </div>;
  }

  const canCapture = recording?.domain === 'translation' ? native
    : recording?.action === 'global' ? canRecordClipboard : canManageClipboard;

  function commitRecording(binding: KeyBinding | null) {
    if (recording?.domain === 'translation') return saveTranslation(recording.action, { binding });
    if (recording?.domain === 'clipboard') return saveClipboard(recording.action, { binding });
  }

  return <div className="settings-sections hotkey-settings">
    <section aria-labelledby="global-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="global-shortcuts-heading">{t('hotkeyGroupGlobal')}</h2>
        {canRecordClipboard && <button type="button" className="settings-action" disabled={restoringGroup !== null} onClick={() => void restore('global')}>{t('restoreDefaultHotKeys')}</button>}
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="global-shortcuts-heading">
        {clipboardRow('global', t('clipboardOpenHistory'), snapshot.clipboardBinding, snapshot.clipboardShortcutEnabled,
          canRecordClipboard ? undefined : t(snapshot.storageError ? 'storageUnavailable' : 'platformUnavailable'))}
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
        {readOnlyRow('shortcuts.switchItem', t('switchItem'), [['↑', '↓']])}
        {readOnlyRow('shortcuts.pin', t(shortcutTitles.pin), [keyLabels(fixedWindowDefaults.pin!)])}
        {readOnlyRow('shortcuts.showShortcuts', t(shortcutTitles.showShortcuts), [keyLabels(fixedWindowDefaults.showShortcuts!)])}
        {readOnlyRow('shortcuts.openSettings', t(shortcutTitles.openSettings), [keyLabels(fixedWindowDefaults.openSettings!)])}
      </div>
    </section>

    <section aria-labelledby="clipboard-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="clipboard-shortcuts-heading">{t('clipboard')}</h2>
        <button type="button" className="settings-action" disabled={!canManageClipboard || restoringGroup !== null} onClick={() => void restore('records')}>{t('restoreDefaultHotKeys')}</button>
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="clipboard-shortcuts-heading">
        {customizableClipboardRecordActions.map(localRow)}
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
        {readOnlyRow('shortcuts.switchCategory', t('switchCategory'), [['←', '→']])}
      </div>
    </section>

    <section aria-labelledby="quick-translate-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="quick-translate-shortcuts-heading">{t('quickTranslate')}</h2>
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="quick-translate-shortcuts-heading">
        {readOnlyRow('shortcuts.quickTranslatePaste', t('clipboardMenuPaste'), [enterKeys],
          platformUnavailable(snapshot.capabilities.autoPaste && snapshot.capabilities.clipboardWrite))}
        {readOnlyRow('shortcuts.quickTranslateCopy', t('copy'), [copyKeys],
          platformUnavailable(snapshot.capabilities.clipboardWrite))}
        {readOnlyRow('shortcuts.switchTranslationService', t('switchTranslationService'), [keyLabels({ code: 'Tab', modifiers: ['shift'] })])}
        {readOnlyRow('shortcuts.switchLanguage', t('switchLanguage'), [keyLabels({ code: 'Tab', modifiers: [] })])}
      </div>
    </section>

    {shortcutError && <SettingsDialog role="alertdialog" title={t('shortcutUnavailable')} description={shortcutError} onClose={() => setShortcutError(null)} onConfirm={() => setShortcutError(null)}>
      <div className="settings-dialog-actions"><button type="button" className="settings-action" data-initial-focus aria-keyshortcuts="Enter" onClick={() => setShortcutError(null)}>{t('alertOk')}</button></div>
    </SettingsDialog>}
    {recording && canCapture && <ShortcutCapture onCancel={() => setRecording(null)} onCommit={commitRecording} />}
  </div>;
}
