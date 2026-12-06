import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import { clipboardPanelShortcuts, clipboardShortcutAvailable, clipboardShortcutLabels, type ClipboardRecordAction } from '../shared/clipboardShortcuts';
import { translationShortcutEnabled } from '../shared/contracts';
import type { MessageKey } from '../shared/i18n';
import { shortcutTitles, type KeyBinding, type ShortcutAction } from '../shared/shortcuts';
import { SettingsDialog } from './SettingsDialog';
import { ShortcutCapture, ShortcutRow, errorCode, shortcutMessage } from './ShortcutCapture';

type ClipboardAction = 'global' | ClipboardRecordAction;
type ShortcutRestoreGroup = 'global' | 'window' | 'records';
type Recorder = { domain: 'clipboard'; action: ClipboardAction } | { domain: 'translation'; action: ShortcutAction };

const recordActionOrder: readonly ClipboardRecordAction[] = [
  'preview', 'pastePlain', 'favorite', 'pin', 'note',
  'translate', 'openTarget', 'delete',
];

const translationHints: Partial<Record<ShortcutAction, MessageKey>> = {
  openTranslation: 'openTranslationHint',
  selection: 'autofillInputHint',
};

const recordHints: Partial<Record<ClipboardRecordAction, MessageKey>> = {
  pastePlain: 'pastePlainHint',
  translate: 'translateRecordHint',
};

export function HotKeySettings({ t, snapshot, native }: Pick<ViewProps, 't' | 'snapshot' | 'native'>) {
  const [recording, setRecording] = useState<Recorder | null>(null);
  const [shortcutError, setShortcutError] = useState<string | null>(null);
  const [restoringGroup, setRestoringGroup] = useState<ShortcutRestoreGroup | null>(null);
  const [savingAction, setSavingAction] = useState<ClipboardAction | null>(null);
  const [savingTranslation, setSavingTranslation] = useState<ShortcutAction | null>(null);
  const pendingClipboard = useRef(false);
  const pendingTranslation = useRef(false);
  const preferences = snapshot.translationPreferences;
  const canManageClipboard = native && !snapshot.storageError;
  const canRecordClipboard = canManageClipboard && snapshot.capabilities.selection;
  const canUseSelection = snapshot.capabilities.selection;
  const macos = snapshot.capabilities.platform === 'macos';
  const clipboardShortcuts = clipboardPanelShortcuts(snapshot);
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

  async function saveTranslation(action: ShortcutAction, change: { binding: KeyBinding | null } | { enabled: boolean }) {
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

const recordSettingKeys: Record<ClipboardRecordAction, string> = {
  preview: 'shortcuts.preview',
  pastePlain: 'shortcuts.pastePlain',
  favorite: 'shortcuts.favorite',
  pin: 'shortcuts.pinRecord',
  note: 'shortcuts.note',
  translate: 'shortcuts.translate',
  openTarget: 'shortcuts.openTarget',
  delete: 'shortcuts.delete',
};

const translationSettingKeys: Record<ShortcutAction, string> = {
  openTranslation: 'shortcuts.openTranslation',
  selection: 'shortcuts.selection',
  focusSearch: 'shortcuts.focusSearch',
  pin: 'shortcuts.pin',
  showShortcuts: 'shortcuts.showShortcuts',
  openSettings: 'shortcuts.openSettings',
};

  function translationRow(action: ShortcutAction) {
    const title = t(shortcutTitles[action]);
    const hintKey = translationHints[action];
    const unavailable = snapshot.storageError
      ? t('storageUnavailable')
      : (action === 'selection' || action === 'openTranslation') && !canUseSelection
        ? t('platformUnavailable')
        : undefined;
    return <div className="settings-search-row" key={action} data-setting-key={translationSettingKeys[action]}>
      <ShortcutRow title={title} label={`${title} ${t('clipboardShortcutLabel')}`}
        subtitle={hintKey ? t(hintKey) : undefined} binding={preferences.shortcuts[action]} macos={macos}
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

  function localRow(action: ClipboardRecordAction) {
    const shortcut = clipboardShortcuts.find((shortcut) => shortcut.action === action)!;
    const hintKey = recordHints[action];
    const hint = shortcut.globalConflict ? t('clipboardShortcutGlobalConflict') : hintKey ? t(hintKey) : undefined;
    return clipboardRow(action, t(clipboardShortcutLabels[action]), shortcut.binding, shortcut.enabled,
      snapshot.storageError ? t('storageUnavailable')
        : canManageClipboard && clipboardShortcutAvailable(snapshot, native, action) ? undefined : t('platformUnavailable'),
      hint, shortcut.globalConflict);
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
        {translationRow('openTranslation')}
        {translationRow('selection')}
      </div>
    </section>
    <section aria-labelledby="window-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="window-shortcuts-heading">{t('hotkeyGroupWindow')}</h2>
        <button type="button" className="settings-action" disabled={!canManageClipboard || restoringGroup !== null} onClick={() => void restore('window')}>{t('restoreDefaultHotKeys')}</button>
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="window-shortcuts-heading">
        {translationRow('focusSearch')}
        {translationRow('pin')}
        {translationRow('showShortcuts')}
        {translationRow('openSettings')}
      </div>
    </section>
    <section aria-labelledby="record-shortcuts-heading">
      <div className="settings-section-heading">
        <h2 id="record-shortcuts-heading">{t('hotkeyGroupRecords')}</h2>
        <button type="button" className="settings-action" disabled={!canManageClipboard || restoringGroup !== null} onClick={() => void restore('records')}>{t('restoreDefaultHotKeys')}</button>
      </div>
      <div className="settings-group hotkey-group" role="group" aria-labelledby="record-shortcuts-heading">
        {recordActionOrder.map(localRow)}
      </div>
    </section>
    {shortcutError && <SettingsDialog role="alertdialog" title={t('shortcutUnavailable')} description={shortcutError} onClose={() => setShortcutError(null)} onConfirm={() => setShortcutError(null)}>
      <div className="settings-dialog-actions"><button type="button" className="settings-action" data-initial-focus aria-keyshortcuts="Enter" onClick={() => setShortcutError(null)}>{t('alertOk')}</button></div>
    </SettingsDialog>}
    {recording && canCapture && <ShortcutCapture onCancel={() => setRecording(null)} onCommit={commitRecording} />}
  </div>;
}
