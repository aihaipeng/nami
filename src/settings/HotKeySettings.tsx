import { useId, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ChevronRight } from 'lucide-react';
import type { ViewProps } from '../App';
import {
  clipboardClearHistoryBinding,
  clipboardShortcutAvailable,
  clipboardShortcutLabels,
  defaultClipboardShortcuts,
} from '../shared/clipboardShortcuts';
import { translationShortcutEnabled } from '../shared/contracts';
import { defaultClipboardBinding, defaultTranslationShortcuts, formatShortcutErrorList, keycapLabels, sameBinding, shortcutTitles, type KeyBinding } from '../shared/shortcuts';
import { SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import {
  ReadOnlyShortcutRow,
  ShortcutCapture,
  ShortcutRow,
  errorCode,
  shortcutMessage,
  useGlobalShortcutRecorder,
  type TranslationGlobalAction,
} from './ShortcutCapture';

export type ShortcutReferenceGroup = 'window' | 'clipboard' | 'quickTranslate';
export type ShortcutReferenceRequest = { group: ShortcutReferenceGroup; nonce: number } | null;

function equalBinding(left: KeyBinding | null | undefined, right: KeyBinding | null | undefined): boolean {
  if (!left && !right) return true;
  if (!left || !right) return false;
  return sameBinding(left, right);
}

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

export function HotKeySettings({
  t,
  snapshot,
  native,
  expandedReferenceRequest,
}: Pick<ViewProps, 't' | 'snapshot' | 'native'> & {
  expandedReferenceRequest?: ShortcutReferenceRequest;
}) {
  const id = useId();
  const toast = useSettingsToast();
  const recorder = useGlobalShortcutRecorder({ snapshot, native, t });
  const [expandedGroups, setExpandedGroups] = useState<Record<ShortcutReferenceGroup, boolean>>(() => ({
    window: expandedReferenceRequest?.group === 'window',
    clipboard: expandedReferenceRequest?.group === 'clipboard',
    quickTranslate: expandedReferenceRequest?.group === 'quickTranslate',
  }));
  const [lastHandledNonce, setLastHandledNonce] = useState<number | undefined>(expandedReferenceRequest?.nonce);
  if (expandedReferenceRequest && expandedReferenceRequest.nonce !== lastHandledNonce) {
    setLastHandledNonce(expandedReferenceRequest.nonce);
    if (!expandedGroups[expandedReferenceRequest.group]) {
      setExpandedGroups((prev) => ({ ...prev, [expandedReferenceRequest.group]: true }));
    }
  }
  const [restoringGlobal, setRestoringGlobal] = useState(false);
  const preferences = snapshot.translationPreferences;
  const canManageClipboard = native && !snapshot.storageError;
  const canUseSelection = snapshot.capabilities.selection;
  const canUseScreenshotTranslation = snapshot.capabilities.screenshotTranslation;
  const primaryModifier = snapshot.capabilities.primaryModifier;
  const { macos, canRecordClipboard } = recorder;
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

  async function restoreGlobal() {
    if (restoringGlobal || recorder.pendingClipboard.current || recorder.pendingTranslation.current || globalIsDefault) return;
    recorder.setRecording(null);
    setRestoringGlobal(true);
    try {
      await invoke('translation_shortcuts_restore', { group: 'global' });
      toast.success(t('settingsResetDone'));
    } catch (error) {
      toast.error(shortcutMessage(errorCode(error), t));
    } finally {
      setRestoringGlobal(false);
    }
  }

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

  function readOnlyRow(settingKey: string, title: string, chords: readonly (readonly string[])[], unavailable?: string, dimmed?: boolean) {
    return <div className="settings-search-row" key={settingKey} data-setting-key={settingKey}>
      <ReadOnlyShortcutRow title={title} chords={chords} unavailable={unavailable} dimmed={dimmed} />
    </div>;
  }

  const standaloneTranslateDimmed = !preferences.quickTranslateEnabled && !(preferences.screenshotTranslateEnabled ?? true);

  function toggleReferenceGroup(group: ShortcutReferenceGroup) {
    setExpandedGroups((prev) => ({ ...prev, [group]: !prev[group] }));
  }

  function renderReferenceGroup(
    group: ShortcutReferenceGroup,
    title: string,
    count: number,
    rows: ReactNode,
  ) {
    const open = expandedGroups[group];
    const panelId = `${id}-ref-${group}`;
    return <div className="settings-group hotkey-group settings-disclosure" key={group}>
      <button
        type="button"
        className="settings-disclosure-trigger"
        aria-expanded={open}
        aria-controls={panelId}
        onClick={() => toggleReferenceGroup(group)}
      >
        <ChevronRight className="settings-disclosure-chevron" data-open={open || undefined} aria-hidden="true" />
        <span className="settings-disclosure-title">{title}</span>
        <span className="settings-disclosure-count">{count}</span>
      </button>
      {open && <div id={panelId} className="settings-disclosure-body" role="group" aria-label={title}>
        {rows}
      </div>}
    </div>;
  }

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
    </section>

    <section aria-labelledby="shortcuts-reference-heading">
      <div className="settings-section-heading">
        <h2 id="shortcuts-reference-heading">{t('shortcutsInAppReferenceHeading')}</h2>
      </div>
      <div className="settings-card-stack">
        {renderReferenceGroup('window', t('hotkeyGroupWindow'), 6, <>
          {readOnlyRow('shortcuts.closeWindow', t('hideWindow'), [['Esc']])}
          {readOnlyRow('shortcuts.focusSearch', t(shortcutTitles.focusSearch), [keyLabels(fixedWindowDefaults.focusSearch!)])}
          {readOnlyRow('shortcuts.switchItem', t('switchItem'), [['↑'], ['↓']])}
          {readOnlyRow('shortcuts.pin', t(shortcutTitles.pin), [keyLabels(fixedWindowDefaults.pin!)])}
          {readOnlyRow('shortcuts.showShortcuts', t(shortcutTitles.showShortcuts), [keyLabels(fixedWindowDefaults.showShortcuts!)])}
          {readOnlyRow('shortcuts.openSettings', t(shortcutTitles.openSettings), [keyLabels(fixedWindowDefaults.openSettings!)])}
        </>)}

        {renderReferenceGroup('clipboard', t('clipboard'), macos ? 15 : 13, <>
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
          {readOnlyRow('shortcuts.clearHistory', t('clipboardClearHistory'), [keyLabels(clipboardClearHistoryBinding(primaryModifier))],
            snapshot.storageError ? t('storageUnavailable') : undefined)}
          {readOnlyRow('shortcuts.clipboardPaste', t('clipboardMenuPaste'), [enterKeys],
            platformUnavailable(snapshot.capabilities.autoPaste))}
          {readOnlyRow('shortcuts.clipboardCopy', t('copy'), [copyKeys],
            platformUnavailable(snapshot.capabilities.clipboardWrite))}
          {macos && readOnlyRow('shortcuts.quickPaste', t('clipboardQuickPaste').replace('{count}', '10'), [[primaryModSymbol, '1-0']],
            platformUnavailable(snapshot.capabilities.autoPaste))}
          {macos && readOnlyRow('shortcuts.quickPastePinned', t('clipboardQuickPastePinned'), [[primaryModSymbol, t('shortcutPinnedLetters')]],
            platformUnavailable(snapshot.capabilities.autoPaste))}
          {readOnlyRow('shortcuts.preview', t(clipboardShortcutLabels.preview), [keyLabels(fixedClipboardDefaults.preview.binding)])}
          {readOnlyRow('shortcuts.openTarget', t(clipboardShortcutLabels.openTarget), [keyLabels(fixedClipboardDefaults.openTarget.binding)],
            platformUnavailable(snapshot.capabilities.clipboardOpenTarget))}
          {readOnlyRow('shortcuts.note', t(clipboardShortcutLabels.note), [keyLabels(fixedClipboardDefaults.note.binding)])}
          {readOnlyRow('shortcuts.openFilterMenu', t('openFilterMenu'), [keyLabels({ code: 'Tab', modifiers: ['shift'] })])}
          {readOnlyRow('shortcuts.switchDetailView', t('switchDetailView'), [['Tab']])}
          {readOnlyRow('shortcuts.switchCategory', t('switchCategory'), [['←'], ['→']])}
        </>)}

        {renderReferenceGroup('quickTranslate', t('quickTranslate'), 4, <>
          {readOnlyRow('shortcuts.quickTranslatePaste', t('clipboardMenuPaste'), [enterKeys],
            platformUnavailable(snapshot.capabilities.autoPaste && snapshot.capabilities.clipboardWrite), standaloneTranslateDimmed)}
          {readOnlyRow('shortcuts.quickTranslateCopy', t('copy'), [copyKeys],
            platformUnavailable(snapshot.capabilities.clipboardWrite), standaloneTranslateDimmed)}
          {readOnlyRow('shortcuts.switchTranslationService', t('switchTranslationService'), [keyLabels({ code: 'Tab', modifiers: ['shift'] })], undefined, standaloneTranslateDimmed)}
          {readOnlyRow('shortcuts.switchLanguage', t('switchLanguage'), [keyLabels({ code: 'Tab', modifiers: [] })], undefined, standaloneTranslateDimmed)}
        </>)}
      </div>
    </section>

    {recorder.recording && recorder.canCapture && <ShortcutCapture onCancel={() => recorder.setRecording(null)} onCommit={recorder.commitRecording} />}
  </div>;
}
