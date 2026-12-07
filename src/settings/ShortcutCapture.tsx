import { Fragment, useEffect, useId, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { X } from 'lucide-react';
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

export function ReadOnlyShortcutRow({ title, subtitle, unavailable, chords }: {
  title: string; subtitle?: string; unavailable?: string; chords: readonly (readonly string[])[];
}) {
  return <div className="settings-field settings-shortcut-row" data-readonly="true">
    <div className="settings-field-main">
      <span className="settings-field-content">{title}</span>
      {subtitle && <p className="settings-field-subtitle">{subtitle}</p>}
    </div>
    {unavailable ? <span className="settings-badge">{unavailable}</span> : <span className="keycaps">
      {chords.map((keys, groupIndex) => <Fragment key={`${groupIndex}-${keys.join('+')}`}>
        {groupIndex > 0 && <span className="settings-shortcut-sep" aria-hidden="true">/</span>}
        {keys.map((key, keyIndex) => <kbd key={`${keyIndex}-${key}`} data-single={[...key].length === 1 ? 'true' : undefined}>{key}</kbd>)}
      </Fragment>)}
    </span>}
  </div>;
}

export function ShortcutRow({ title, subtitle, subtitleConflict, unavailable, label, binding, macos, recording, enabled, saving, onEnabled, onToggle, onClear, t }: {
  title: string; subtitle?: string; subtitleConflict?: boolean; unavailable?: string; label: string; binding: KeyBinding | null; macos: boolean;
  recording: boolean; enabled: boolean; saving?: boolean; onEnabled: (enabled: boolean) => void;
  onToggle: () => void; onClear: () => void; t: Translate;
}) {
  const labelId = useId();
  return <div className="settings-field settings-shortcut-row">
    <div className="settings-field-main">
      <span id={labelId} className="settings-field-content">{title}</span>
      {subtitle && <p className="settings-field-subtitle" data-conflict={subtitleConflict || undefined}>{subtitle}</p>}
    </div>
    {unavailable ? <span className="settings-badge">{unavailable}</span> : <>
      <ShortcutRecorder label={label} binding={binding} macos={macos} recording={recording}
        saving={saving} onToggle={onToggle} onClear={onClear} t={t} />
      <input className="settings-checkbox" type="checkbox" aria-labelledby={labelId} aria-description={subtitle} aria-disabled={saving || undefined}
        checked={enabled} onChange={(event) => { if (!saving) onEnabled(event.target.checked); }} />
    </>}
  </div>;
}

function ShortcutRecorder({ label, binding, macos, recording, saving, onToggle, onClear, t }: {
  label: string; binding: KeyBinding | null; macos: boolean; recording: boolean; saving?: boolean;
  onToggle: () => void; onClear: () => void; t: Translate;
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  const keys = binding ? keycapLabels(binding, macos, t) : [];
  useEffect(() => { if (recording) trigger.current?.focus({ preventScroll: true }); }, [recording]);

  return <div className="settings-recorder-wrap" data-recording={recording || undefined}>
    <button ref={trigger} type="button" className="settings-recorder" aria-label={label}
      aria-description={recording ? t('shortcutRecordingInstructions') : keys.join(' ') || undefined}
      aria-pressed={recording} aria-disabled={saving || undefined}
      onClick={() => { if (!saving) onToggle(); }}>
      {recording ? <span className="settings-recorder-prompt">{t('pressShortcut')}</span>
        : binding ? <span className="keycaps" aria-hidden="true">{keys.map((key) => <kbd key={key} data-single={[...key].length === 1 ? 'true' : undefined}>{key}</kbd>)}</span>
          : <span className="settings-recorder-empty">{t('addHotkey')}</span>}
    </button>
    {binding && <button type="button" className="settings-clear" aria-label={t('clearShortcut')}
      disabled={saving} onClick={() => { trigger.current?.focus({ preventScroll: true }); onClear(); }}><X aria-hidden="true" /></button>}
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
