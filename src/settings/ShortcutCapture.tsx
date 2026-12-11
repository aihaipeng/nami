import { Fragment, useEffect, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Trash2 } from 'lucide-react';
import type { Translate } from '../shared/i18n';
import { bindingFromEvent, keycapLabels, modifierKey, shortcutActions, shortcutTitles, type KeyBinding, type ShortcutAction } from '../shared/shortcuts';

export function shortcutMessage(code: string, t: Translate) {
  if (code === 'shortcut_clipboard_panel') return t('clipboardShortcutConflict');
  if (code === 'shortcut_registration') return t('clipboardShortcutRegistration');
  if (code.startsWith('storage_')) return t('clipboardSettingsSaveFailed');
  if (code === 'shortcut_reserved_quick_paste') return t('shortcutReservedQuickPaste');
  if (code === 'shortcut_reserved_record_menu') return t('shortcutReservedRecordMenu');
  if (code === 'shortcut_reserved_close_window') return t('shortcutReservedCloseWindow');
  if (code === 'shortcut_reserved_fixed') return t('shortcutReservedFixed');
  if (code === 'shortcut_modifier') return t('shortcutModifier');
  if (code === 'shortcut_global_modifier') return t('shortcutGlobalModifier');
  if (code === 'shortcut_clipboard') return t('shortcutClipboard');
  if (code.startsWith('shortcut_conflict:')) {
    const action = code.slice('shortcut_conflict:'.length) as ShortcutAction;
    return shortcutActions.includes(action) ? t('shortcutConflict').replace('{title}', t(shortcutTitles[action])) : t('shortcutKey');
  }
  return t('shortcutKey');
}

export function errorCode(error: unknown) {
  if (typeof error === 'string') return error;
  if (error instanceof Error) return error.message;
  return 'shortcut_key';
}

export function ReadOnlyShortcutRow({ title, unavailable, dimmed, chords }: {
  title: string; unavailable?: string; dimmed?: boolean; chords: readonly (readonly string[])[];
}) {
  return <div className="settings-field settings-shortcut-row" data-readonly="true" data-dimmed={dimmed || undefined}>
    <div className="settings-field-main">
      <span className="settings-field-content">{title}</span>
    </div>
    {unavailable ? <span className="settings-badge">{unavailable}</span> : <span className="keycaps">
      {chords.map((keys, groupIndex) => <Fragment key={`${groupIndex}-${keys.join('+')}`}>
        {groupIndex > 0 && <span className="settings-shortcut-sep" aria-hidden="true">/</span>}
        {keys.map((key, keyIndex) => <kbd key={`${keyIndex}-${key}`} data-single={[...key].length === 1 ? 'true' : undefined}>{key}</kbd>)}
      </Fragment>)}
    </span>}
  </div>;
}

export function ShortcutRow({ title, unavailable, label, binding, macos, recording, dimmed, saving, onToggle, onClear, t }: {
  title: string; unavailable?: string; label: string; binding: KeyBinding | null; macos: boolean;
  recording: boolean; dimmed?: boolean; saving?: boolean;
  onToggle: () => void; onClear: () => void; t: Translate;
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  const focusAfterClear = useRef(false);
  const keys = binding ? keycapLabels(binding, macos, t) : [];
  useEffect(() => {
    if (!recording && !(focusAfterClear.current && !binding)) return;
    focusAfterClear.current = false;
    trigger.current?.focus({ preventScroll: true });
  }, [binding, recording]);

  const renderControl = () => {
    if (unavailable) {
      return <span className="settings-badge">{unavailable}</span>;
    }
    const isBound = Boolean(binding && !recording);
    return <>
      <div
        className="settings-recorder-wrap"
        data-recording={recording ? 'true' : undefined}
      >
        <button
          ref={trigger}
          type="button"
          className={isBound ? 'settings-recorder settings-shortcut-bound' : 'settings-recorder'}
          aria-label={isBound ? `${label}: ${keys.join(' ')}` : label}
          aria-description={recording ? t('shortcutRecordingInstructions') : undefined}
          aria-pressed={recording}
          aria-disabled={saving || undefined}
          onClick={() => { if (!saving) onToggle(); }}
        >
          {isBound ? (
            <span className="keycaps">
              {keys.map((key, keyIndex) => <kbd key={`${keyIndex}-${key}`} data-single={[...key].length === 1 ? 'true' : undefined}>{key}</kbd>)}
            </span>
          ) : (
            <span className={recording ? 'settings-recorder-prompt' : 'settings-recorder-empty'}>
              {recording ? t('pressShortcut') : t('addShortcut')}
            </span>
          )}
        </button>
      </div>
      {isBound && (
        <button
          type="button"
          className="settings-shortcut-delete"
          aria-label={t('clearShortcutActionAriaLabel').replace('{action}', title)}
          title={t('clearShortcut')}
          disabled={saving}
          onClick={() => {
            if (saving) return;
            focusAfterClear.current = true;
            onClear();
          }}
        >
          <Trash2 aria-hidden="true" />
        </button>
      )}
    </>;
  };

  return <div className="settings-field settings-shortcut-row" data-dimmed={dimmed || undefined}>
    <div className="settings-field-main">
      <span className="settings-field-content">{title}</span>
    </div>
    {renderControl()}
  </div>;
}

let activeCaptureToken = 0;

export function ShortcutCapture({ onCancel, onCommit }: { onCancel: () => void; onCommit: (binding: KeyBinding) => void | Promise<void> }) {
  const cancel = useRef(onCancel);
  const commit = useRef(onCommit);
  cancel.current = onCancel;
  commit.current = onCommit;
  useEffect(() => {
    const token = ++activeCaptureToken;
    let pendingCommit: Promise<void> | null = null;
    void invoke('translation_shortcut_capture', { active: true }).catch(() => {});
    const onKey = (event: KeyboardEvent) => {
      if (event.repeat || event.isComposing || event.keyCode === 229) return;
      const binding = bindingFromEvent(event);
      if (!binding || modifierKey(binding.code)) return;
      event.preventDefault();
      event.stopPropagation();
      if (binding.code === 'Escape' && binding.modifiers.length === 0) {
        cancel.current();
        return;
      }
      const result = commit.current(binding);
      if (result && typeof result.finally === 'function') pendingCommit = result;
    };
    const onPointer = (event: MouseEvent) => {
      const row = document.querySelector('[data-recording]');
      if (row && event.target instanceof Node && row.contains(event.target)) return;
      cancel.current();
    };
    const onBlur = () => cancel.current();
    window.addEventListener('blur', onBlur);
    window.addEventListener('keydown', onKey, true);
    window.addEventListener('mousedown', onPointer, true);
    return () => {
      window.removeEventListener('blur', onBlur);
      window.removeEventListener('keydown', onKey, true);
      window.removeEventListener('mousedown', onPointer, true);
      const release = () => {
        if (activeCaptureToken === token) {
          void invoke('translation_shortcut_capture', { active: false }).catch(() => {});
        }
      };
      if (pendingCommit) void pendingCommit.finally(release);
      else release();
    };
  }, []);
  return null;
}
