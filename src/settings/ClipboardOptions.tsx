import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { AppWindow, FileText, Image, Plus, X } from 'lucide-react';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import {
  DEFAULT_HOVER_PREVIEW_DELAY_MS,
  DEFAULT_MAX_IMAGE_CAPTURE_MB,
  DEFAULT_MAX_TEXT_CAPTURE_MB,
  MAX_HOVER_PREVIEW_DELAY_MS,
  MAX_IMAGE_CAPTURE_MB,
  MAX_TEXT_CAPTURE_MB,
  MIN_IMAGE_CAPTURE_MB,
  MIN_TEXT_CAPTURE_MB,
} from '../shared/clipboardShortcuts';
import type { MessageKey, Translate } from '../shared/i18n';
import { SETTINGS_AUTO_SAVE_DELAY_MS, registerSettingsFlush } from './autoSave';
import { SettingHintTip } from './SettingHintTip';
import { errorCode } from './ShortcutCapture';

type ExcludedApp = { bundleId: string; name: string; iconDataUrl?: string };
type Options = {
  excludedApps: ExcludedApp[];
  ignoredPasteboardTypes?: string[];
  ignoredRegexps?: string[];
  ignoreSecrets?: boolean;
  pasteAsPlainText: boolean;
  hoverPreviewEnabled?: boolean;
  hoverPreviewDelayMs?: number;
  linkPreviewEnabled?: boolean;
  maxTextSizeMb?: number;
  maxImageSizeMb?: number;
};
const UNIVERSAL_CLIPBOARD_TYPE = 'com.apple.is-remote-clipboard';

function Setting({ label, hint, t, children }: { label: string; hint?: string; t?: Translate; children: ReactNode }) {
  return <div className="settings-field clipboard-option-row">
    {hint && t ? <div className="settings-shortcut-name">
      <span className="settings-field-content">{label}</span>
      <SettingHintTip label={t('shortcutHintLabel').replace('{title}', label)} text={hint} />
    </div> : <div className="settings-field-content">{label}</div>}
    {children}
  </div>;
}

export function useClipboardOptions(available: boolean, activity?: ActivityTracker) {
  const [options, setOptions] = useState<Options>();
  const [loadError, setLoadError] = useState(false);
  const [revision, reload] = useState(0);
  const activityRef = useRef(activity);
  activityRef.current = activity;
  useEffect(() => {
    if (!available) return;
    let current = true;
    const endActivity = beginActivity(activityRef.current);
    void invoke<Options>('clipboard_options_get')
      .then((value) => { if (current) setOptions(value); }, () => { if (current) setLoadError(true); })
      .finally(endActivity);
    return () => { current = false; endActivity(); };
  }, [available, revision]);
  return { options, setOptions, loadError, retry: () => { setLoadError(false); reload((value) => value + 1); } };
}

type OptionsState = ReturnType<typeof useClipboardOptions>;

function ruleErrorMessage(error: unknown, kind: 'type' | 'regex'): MessageKey {
  const code = errorCode(error);
  if (code === 'clipboard_exclusions_full') return 'clipboardExclusionsFull';
  if (code === 'clipboard_invalid_pasteboard_type') return 'clipboardInvalidType';
  if (code === 'clipboard_invalid_regex') return 'clipboardInvalidRegex';
  return kind === 'type' ? 'clipboardSettingsSaveFailed' : 'clipboardSettingsSaveFailed';
}

export function ClipboardIgnoreRules({ t, state, available, storageUnavailable = false }: { t: Translate; state: OptionsState; available: boolean; storageUnavailable?: boolean }) {
  const [busy, setBusy] = useState(false);
  const [savingPreset, setSavingPreset] = useState<'universal' | 'secrets' | null>(null);
  const pending = useRef(false);
  const [error, setError] = useState(false);
  const add = useRef<HTMLButtonElement>(null);
  const apps = state.options?.excludedApps;
  const ignoredTypes = state.options?.ignoredPasteboardTypes ?? [];
  const ignoredRegexps = state.options?.ignoredRegexps ?? [];
  const ignoreUniversal = ignoredTypes.includes(UNIVERSAL_CLIPBOARD_TYPE);
  const ignoreSecrets = Boolean(state.options?.ignoreSecrets);
  const [typeOpen, setTypeOpen] = useState(false);
  const [typeDraft, setTypeDraft] = useState('');
  const [typeError, setTypeError] = useState<MessageKey | null>(null);
  const [regexOpen, setRegexOpen] = useState(false);
  const [regexDraft, setRegexDraft] = useState('');
  const [regexError, setRegexError] = useState<MessageKey | null>(null);
  const [presetError, setPresetError] = useState<MessageKey | null>(null);

  async function change(bundleId?: string, trigger?: HTMLButtonElement) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError(false);
    try {
      const next = bundleId
        ? await invoke<ExcludedApp[]>('clipboard_excluded_app_remove', { bundleId })
        : await invoke<ExcludedApp[] | null>('clipboard_excluded_app_pick');
      if (next) {
        if (trigger && trigger === document.activeElement) add.current?.focus({ preventScroll: true });
        state.setOptions((previous) => previous && { ...previous, excludedApps: next });
      }
    } catch { setError(true); }
    finally {
      pending.current = false;
      setBusy(false);
    }
  }

  async function submitType() {
    if (pending.current || !state.options) return false;
    const value = typeDraft.trim();
    if (!value) { setTypeError('clipboardInvalidType'); return false; }
    pending.current = true;
    setBusy(true);
    setTypeError(null);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_add', { pasteboardType: value });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      setTypeDraft('');
      return true;
    } catch (err) { setTypeError(ruleErrorMessage(err, 'type')); return false; }
    finally { pending.current = false; setBusy(false); }
  }

  async function removeType(pasteboardType: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setTypeError(null);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_remove', { pasteboardType });
      if (trigger && trigger === document.activeElement) fallback?.focus({ preventScroll: true });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
    } catch { setTypeError('clipboardSettingsSaveFailed'); }
    finally { pending.current = false; setBusy(false); }
  }

  async function updateType(oldPasteboardType: string, nextValue: string) {
    if (pending.current || !state.options) return false;
    const value = nextValue.trim();
    if (!value) { setTypeError('clipboardInvalidType'); return false; }
    pending.current = true;
    setBusy(true);
    setTypeError(null);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_update', { oldPasteboardType, newPasteboardType: value });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      return true;
    } catch (err) {
      setTypeError(ruleErrorMessage(err, 'type'));
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  async function toggleUniversalClipboard(enabled: boolean) {
    if (pending.current || !state.options) return;
    pending.current = true;
    setSavingPreset('universal');
    setPresetError(null);
    setTypeError(null);
    try {
      const next = await invoke<string[]>(enabled ? 'clipboard_ignored_type_add' : 'clipboard_ignored_type_remove', { pasteboardType: UNIVERSAL_CLIPBOARD_TYPE });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
    } catch (err) { setPresetError(ruleErrorMessage(err, 'type')); }
    finally { pending.current = false; setSavingPreset(null); }
  }

  async function toggleIgnoreSecrets(enabled: boolean) {
    if (pending.current || !state.options) return;
    pending.current = true;
    setSavingPreset('secrets');
    setPresetError(null);
    try {
      const next = await invoke<boolean>('clipboard_ignore_secrets_set', { enabled });
      state.setOptions((previous) => previous && { ...previous, ignoreSecrets: next });
    } catch { setPresetError('clipboardSettingsSaveFailed'); }
    finally { pending.current = false; setSavingPreset(null); }
  }

  async function submitRegex() {
    if (pending.current || !state.options) return false;
    if (!regexDraft.trim()) { setRegexError('clipboardInvalidRegex'); return false; }
    pending.current = true;
    setBusy(true);
    setRegexError(null);
    try {
      const next = await invoke<string[]>('clipboard_ignored_regex_add', { pattern: regexDraft });
      state.setOptions((previous) => previous && { ...previous, ignoredRegexps: next });
      setRegexDraft('');
      return true;
    } catch (err) { setRegexError(ruleErrorMessage(err, 'regex')); return false; }
    finally { pending.current = false; setBusy(false); }
  }

  async function removeRegex(pattern: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setRegexError(null);
    try {
      const next = await invoke<string[]>('clipboard_ignored_regex_remove', { pattern });
      if (trigger && trigger === document.activeElement) fallback?.focus({ preventScroll: true });
      state.setOptions((previous) => previous && { ...previous, ignoredRegexps: next });
    } catch { setRegexError('clipboardSettingsSaveFailed'); }
    finally { pending.current = false; setBusy(false); }
  }

  return <section aria-labelledby="clipboard-ignore-rules-heading">
    <div className="settings-section-heading clipboard-section-heading">
      <h2 id="clipboard-ignore-rules-heading">{t('clipboardIgnoreRulesHeading')}</h2>
      {!available && <span className="settings-badge">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</span>}
    </div>
    {available && <div className="settings-group clipboard-ignore-group">
      <div className="clipboard-ignore-block">
        <div className="settings-field clipboard-ignore-row">
          <div className="settings-shortcut-name">
            <span id="clipboard-excluded-heading" className="settings-field-content">{t('clipboardExcludedAppsHeading')}</span>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardExcludedAppsHeading'))} text={t('clipboardExcludedAppsDescription')} />
          </div>
          <button type="button" ref={add} className="settings-action clipboard-icon-button clipboard-ignore-add" disabled={!apps} aria-disabled={busy || undefined}
            title={t('clipboardAddApp')} aria-label={t('clipboardAddApp')} aria-description={t('clipboardExcludedAppsDescription')}
            onClick={() => void change()}><Plus aria-hidden="true" /></button>
        </div>
        {!!apps?.length && <ul className="clipboard-ignore-chips clipboard-excluded-list" role="list" aria-labelledby="clipboard-excluded-heading">
          {apps.map(({ bundleId, name, iconDataUrl }) => {
            const duplicate = apps.some((app) => app.bundleId !== bundleId && app.name === name);
            const identity = duplicate ? `${name} (${bundleId})` : name;
            const remove = t('clipboardRemoveApp').replace('{app}', identity);
            return <li className="clipboard-ignore-chip" key={bundleId}>
              <ExcludedAppIcon url={iconDataUrl} />
              <span className="clipboard-excluded-label" title={bundleId}>{name}</span>
              {duplicate && <ClipboardSettingTip label={t('clipboardAboutExcludedApp').replace('{app}', identity)} text={bundleId} />}
              <button type="button" aria-disabled={busy || undefined} className="settings-action clipboard-icon-button clipboard-chip-remove" title={remove}
                aria-label={remove} onClick={(event) => void change(bundleId, event.currentTarget)}><X aria-hidden="true" /></button>
            </li>;
          })}
        </ul>}
        {error && <p className="clipboard-setting-note" role="alert">{t('clipboardManageAppsFailed')}</p>}
      </div>

      <IgnoreRuleBlock
        headingId="clipboard-ignored-types-heading"
        heading={t('clipboardIgnoredTypesHeading')}
        note={t('clipboardIgnoredTypesNote')}
        tipLabel={t('shortcutHintLabel').replace('{title}', t('clipboardIgnoredTypesHeading'))}
        addLabel={t('clipboardAddType')}
        submitLabel={t('clipboardAddRule')}
        placeholder={t('clipboardIgnoredTypesPlaceholder')}
        items={ignoredTypes}
        removeLabel={(value) => t('clipboardRemoveType').replace('{type}', value)}
        editLabel={(value) => t('clipboardEditType').replace('{type}', value)}
        open={typeOpen}
        onOpenChange={(next) => { setTypeOpen(next); if (!next) { setTypeDraft(''); setTypeError(null); } }}
        draft={typeDraft}
        onDraftChange={(value) => { setTypeDraft(value); setTypeError(null); }}
        error={typeError ? t(typeError) : null}
        onClearError={() => setTypeError(null)}
        ready={Boolean(state.options)}
        busy={busy}
        onSubmit={submitType}
        onEdit={updateType}
        onRemove={removeType}
      />

      <IgnoreRuleBlock
        headingId="clipboard-ignored-regex-heading"
        heading={t('clipboardIgnoredRegexHeading')}
        note={t('clipboardIgnoredRegexNote')}
        tipLabel={t('shortcutHintLabel').replace('{title}', t('clipboardIgnoredRegexHeading'))}
        addLabel={t('clipboardAddRegex')}
        submitLabel={t('clipboardAddRule')}
        placeholder={t('clipboardIgnoredRegexPlaceholder')}
        items={ignoredRegexps}
        removeLabel={(value) => t('clipboardRemoveRegex').replace('{pattern}', value)}
        open={regexOpen}
        onOpenChange={(next) => { setRegexOpen(next); if (!next) { setRegexDraft(''); setRegexError(null); } }}
        draft={regexDraft}
        onDraftChange={(value) => { setRegexDraft(value); setRegexError(null); }}
        error={regexError ? t(regexError) : null}
        ready={Boolean(state.options)}
        busy={busy}
        onSubmit={submitRegex}
        onRemove={removeRegex}
      />

      <div className="clipboard-ignore-block">
        <div className="settings-field">
          <div className="settings-shortcut-name">
            <span id="clipboard-ignore-universal-label" className="settings-field-content">{t('clipboardIgnoreUniversal')}</span>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardIgnoreUniversal'))} text={t('clipboardIgnoreUniversalNote')} />
          </div>
          <input className="settings-checkbox" id="clipboard-ignore-universal" type="checkbox"
            aria-labelledby="clipboard-ignore-universal-label" aria-description={t('clipboardIgnoreUniversalNote')}
            checked={ignoreUniversal} disabled={!state.options} aria-disabled={savingPreset === 'universal' || undefined}
            onChange={(event) => { if (!pending.current) void toggleUniversalClipboard(event.target.checked); }} />
        </div>
        <div className="settings-field">
          <div className="settings-shortcut-name">
            <span id="clipboard-ignore-secrets-label" className="settings-field-content">{t('clipboardIgnoreSecrets')}</span>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardIgnoreSecrets'))} text={t('clipboardIgnoreSecretsNote')} />
          </div>
          <input className="settings-checkbox" id="clipboard-ignore-secrets" type="checkbox"
            aria-labelledby="clipboard-ignore-secrets-label" aria-description={t('clipboardIgnoreSecretsNote')}
            checked={ignoreSecrets} disabled={!state.options} aria-disabled={savingPreset === 'secrets' || undefined}
            onChange={(event) => { if (!pending.current) void toggleIgnoreSecrets(event.target.checked); }} />
        </div>
        {presetError && <p className="clipboard-setting-note" role="alert">{t(presetError)}</p>}
      </div>
    </div>}
  </section>;
}

function IgnoreRuleBlock({
  headingId, heading, note, tipLabel, addLabel, submitLabel, placeholder, items, removeLabel, editLabel,
  open, onOpenChange, draft, onDraftChange, error, onClearError, ready, busy, onSubmit, onEdit, onRemove,
}: {
  headingId: string; heading: string; note: string; tipLabel: string; addLabel: string; submitLabel: string; placeholder: string;
  items: string[]; removeLabel: (value: string) => string; editLabel?: (value: string) => string; open: boolean; onOpenChange: (open: boolean) => void;
  draft: string; onDraftChange: (value: string) => void; error: string | null; onClearError?: () => void; ready: boolean; busy: boolean;
  onSubmit: () => Promise<boolean>; onEdit?: (oldValue: string, nextValue: string) => Promise<boolean>; onRemove: (value: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) => Promise<void>;
}) {
  const addButton = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const editInputRef = useRef<HTMLInputElement>(null);
  const chipListRef = useRef<HTMLUListElement>(null);
  const restoreEditFocus = useRef<string | null>(null);
  const editAutoSaveTimer = useRef<number | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState('');

  function clearEditAutoSave() {
    if (editAutoSaveTimer.current !== null) {
      window.clearTimeout(editAutoSaveTimer.current);
      editAutoSaveTimer.current = null;
    }
  }

  useEffect(() => () => clearEditAutoSave(), []);
  useEffect(() => {
    if (open) inputRef.current?.focus({ preventScroll: true });
  }, [open]);
  useEffect(() => {
    clearEditAutoSave();
    if (editing !== null) {
      editInputRef.current?.focus({ preventScroll: true });
      editInputRef.current?.select();
    } else if (restoreEditFocus.current) {
      const targetValue = restoreEditFocus.current;
      restoreEditFocus.current = null;
      const buttons = chipListRef.current?.querySelectorAll<HTMLButtonElement>('.clipboard-rule-edit-trigger');
      const match = buttons ? Array.from(buttons).find((btn) => btn.dataset.ruleValue === targetValue) : null;
      (match ?? addButton.current)?.focus({ preventScroll: true });
    }
  }, [editing]);
  useEffect(() => {
    if (editing !== null && !items.includes(editing)) { clearEditAutoSave(); setEditing(null); setEditDraft(''); }
  }, [items, editing]);

  function close(restoreFocus = false) {
    onOpenChange(false);
    if (restoreFocus) addButton.current?.focus({ preventScroll: true });
  }

  const inFlightEdit = useRef<Promise<boolean> | null>(null);

  async function saveEdit(restoreFocus = true): Promise<boolean> {
    clearEditAutoSave();
    const target = editing;
    if (target === null || !onEdit) return false;
    const shouldRestoreFocus = restoreFocus && document.activeElement === editInputRef.current;
    const trimmed = editDraft.trim();
    if (trimmed === target) {
      onClearError?.();
      if (shouldRestoreFocus) restoreEditFocus.current = target;
      setEditing((current) => current === target ? null : current);
      setEditDraft('');
      return true;
    }
    let task!: Promise<boolean>;
    task = (async () => {
      const saved = await onEdit(target, editDraft);
      if (saved) {
        if (shouldRestoreFocus) restoreEditFocus.current = trimmed;
        setEditing((current) => current === target ? null : current);
        setEditDraft('');
      }
      return saved;
    })();
    inFlightEdit.current = task;
    try { return await task; }
    finally { if (inFlightEdit.current === task) inFlightEdit.current = null; }
  }

  const latestSaveEditRef = useRef(saveEdit);
  latestSaveEditRef.current = saveEdit;
  const editFlushRef = useRef<() => 'ok' | Promise<'ok'>>(() => {
    if (inFlightEdit.current) return inFlightEdit.current.then(() => 'ok');
    if (editing !== null && editDraft.trim() && editDraft.trim() !== editing) {
      return saveEdit(false).then(() => 'ok');
    }
    return 'ok';
  });
  editFlushRef.current = () => {
    if (inFlightEdit.current) return inFlightEdit.current.then(() => 'ok');
    if (editing !== null && editDraft.trim() && editDraft.trim() !== editing) {
      return saveEdit(false).then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => editFlushRef.current()), []);

  function handleEditChange(nextValue: string) {
    setEditDraft(nextValue);
    onClearError?.();
    clearEditAutoSave();
    if (editing === null || !onEdit) return;
    const trimmed = nextValue.trim();
    if (!trimmed || trimmed === editing) return;
    editAutoSaveTimer.current = window.setTimeout(() => {
      editAutoSaveTimer.current = null;
      void latestSaveEditRef.current(true);
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
  }

  return <div className="clipboard-ignore-block">
    <div className="settings-field clipboard-ignore-row">
      <div className="settings-shortcut-name">
        <span id={headingId} className="settings-field-content">{heading}</span>
        <SettingHintTip label={tipLabel} text={note} />
      </div>
      <button type="button" ref={addButton} className="settings-action clipboard-icon-button clipboard-ignore-add"
        title={addLabel} aria-label={addLabel} aria-description={note} aria-expanded={open}
        disabled={!ready} aria-disabled={busy || undefined}
        onMouseDown={(event) => { event.preventDefault(); }}
        onClick={() => {
          if (busy) return;
          clearEditAutoSave();
          if (editing !== null && editDraft.trim() && editDraft.trim() !== editing) {
            void saveEdit(false).then((saved) => { if (saved) onOpenChange(!open); });
            return;
          }
          setEditing(null);
          setEditDraft('');
          onOpenChange(!open);
        }}><Plus aria-hidden="true" /></button>
    </div>
    {!!items.length && <ul ref={chipListRef} className="clipboard-ignore-chips clipboard-rule-list" role="list" aria-labelledby={headingId}>
      {items.map((value) => {
        const remove = removeLabel(value);
        if (onEdit && editing === value) {
          return <li className="clipboard-ignore-chip clipboard-ignore-chip-editing" key={value}>
            <form className="clipboard-rule-inline-editor" onSubmit={(event) => { event.preventDefault(); void saveEdit(true); }}>
              <input ref={editInputRef} type="text" className="settings-text-input clipboard-rule-input" value={editDraft}
                style={{ width: `${Math.min(48, Math.max(16, editDraft.length + 2))}ch`, maxWidth: '100%' }}
                disabled={!ready} readOnly={busy} spellCheck={false} autoComplete="off"
                aria-label={editLabel ? editLabel(value) : heading} aria-invalid={error ? true : undefined}
                onChange={(event) => handleEditChange(event.target.value)}
                onBlur={() => {
                  if (busy) return;
                  const trimmed = editDraft.trim();
                  if (!trimmed || trimmed === editing) {
                    clearEditAutoSave();
                    onClearError?.();
                    setEditing(null);
                    setEditDraft('');
                  } else {
                    void saveEdit(false);
                  }
                }}
                onKeyDown={(event) => {
                  if (event.key === 'Escape') {
                    event.preventDefault();
                    event.stopPropagation();
                    clearEditAutoSave();
                    onClearError?.();
                    restoreEditFocus.current = value;
                    setEditing(null);
                    setEditDraft('');
                  }
                }} />
            </form>
          </li>;
        }
        return <li className="clipboard-ignore-chip" key={value}>
          {onEdit ? <button type="button" data-rule-value={value} className="clipboard-rule-edit-trigger" title={editLabel ? editLabel(value) : value}
            aria-label={editLabel ? editLabel(value) : value} disabled={!ready} aria-disabled={busy || undefined}
            onMouseDown={(event) => { if (editing !== null) event.preventDefault(); }}
            onClick={() => {
              if (busy) return;
              if (editing !== null && editing !== value && editDraft.trim() && editDraft.trim() !== editing) {
                void saveEdit(false).then((saved) => {
                  if (saved) { onOpenChange(false); onClearError?.(); setEditing(value); setEditDraft(value); }
                });
                return;
              }
              clearEditAutoSave();
              onOpenChange(false); onClearError?.(); setEditing(value); setEditDraft(value);
            }}>
            <code className="clipboard-rule-value">{value}</code>
          </button> : <code className="clipboard-rule-value" title={value}>{value}</code>}
          <button type="button" aria-disabled={busy || undefined} className="settings-action clipboard-icon-button clipboard-chip-remove" title={remove}
            aria-label={remove}
            onMouseDown={(event) => { if (editing !== null) event.preventDefault(); }}
            onClick={(event) => {
              if (busy) return;
              const trigger = event.currentTarget;
              if (editing !== null && editDraft.trim() && editDraft.trim() !== editing) {
                void saveEdit(false).then((saved) => {
                  if (saved) void onRemove(value, trigger, addButton.current);
                });
                return;
              }
              clearEditAutoSave();
              if (editing !== null) { setEditing(null); setEditDraft(''); }
              void onRemove(value, trigger, addButton.current);
            }}><X aria-hidden="true" /></button>
        </li>;
      })}
    </ul>}
    {open && <form className="clipboard-rule-composer"
      onSubmit={(event) => {
        event.preventDefault();
        void onSubmit().then((added) => { if (added) inputRef.current?.focus({ preventScroll: true }); });
      }}
      onBlur={(event) => {
        if (busy || draft.trim() || error) return;
        const next = event.relatedTarget as Node | null;
        if (!event.currentTarget.contains(next) && next !== addButton.current) close();
      }}>
      <input ref={inputRef} type="text" className="settings-text-input clipboard-rule-input" value={draft}
        disabled={!ready} readOnly={busy} spellCheck={false} autoComplete="off"
        aria-label={heading} aria-description={note} aria-invalid={error ? true : undefined}
        placeholder={placeholder} onChange={(event) => onDraftChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Escape') {
            event.preventDefault();
            event.stopPropagation();
            close(true);
          }
        }} />
      <button type="submit" className="settings-action clipboard-composer-submit" disabled={!ready || !draft.trim()} aria-disabled={busy || undefined}>{submitLabel}</button>
    </form>}
    {error && <p className="clipboard-setting-note" role="alert">{error}</p>}
  </div>;
}

function ExcludedAppIcon({ url }: { url?: string }) {
  const [failed, setFailed] = useState<string>();
  return url && url !== failed
    ? <img className="clipboard-excluded-icon" src={url} alt="" onError={() => setFailed(url)} />
    : <AppWindow className="clipboard-excluded-icon clipboard-icon-fallback" aria-hidden="true" />;
}

export function ClipboardSettingTip({ label, text }: { label: string; text: string }) {
  return <SettingHintTip label={label} text={text} className="clipboard-tip-trigger" width={220} />;
}

const RESTORED_NOTICE_MS = 4000;

function formatNumberRangeNote(
  t: Translate,
  key: 'settingsNumberRangeError' | 'settingsNumberRestored',
  min: number,
  max: number,
) {
  const formatter = new Intl.NumberFormat(t.locale ?? 'en');
  return t(key)
    .replace('{min}', formatter.format(min))
    .replace('{max}', formatter.format(max));
}

function CaptureSizeLimitRow({
  id,
  icon: Icon,
  label,
  help,
  unit,
  saved,
  min,
  max,
  available,
  ready,
  t,
  onSave,
  onError,
}: {
  id: string;
  icon: typeof FileText;
  label: string;
  help: string;
  unit: string;
  saved: number;
  min: number;
  max: number;
  available: boolean;
  ready: boolean;
  t: Translate;
  onSave: (value: number) => Promise<void>;
  onError: (failed: boolean) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const [restored, setRestored] = useState(false);
  const saving = useRef(false);
  const pending = useRef<number | null>(null);
  const inFlight = useRef<Promise<void> | null>(null);
  const autoSaveTimer = useRef<number | null>(null);
  const restoreTimer = useRef<number | null>(null);
  const draftSeq = useRef(0);
  const savedRef = useRef(saved);
  savedRef.current = saved;
  const onSaveRef = useRef(onSave);
  onSaveRef.current = onSave;
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  const trimmed = draft?.trim() ?? '';
  const parsed = /^\d+$/.test(trimmed) ? Number(trimmed) : Number.NaN;
  const valid = Number.isInteger(parsed) && parsed >= min && parsed <= max;
  const invalid = draft !== null && !valid;

  function clearAutoSave() {
    if (autoSaveTimer.current !== null) {
      window.clearTimeout(autoSaveTimer.current);
      autoSaveTimer.current = null;
    }
  }

  function clearRestored() {
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
    setRestored(false);
  }

  function showRestored() {
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
    }
    setRestored(true);
    restoreTimer.current = window.setTimeout(() => {
      restoreTimer.current = null;
      setRestored(false);
    }, RESTORED_NOTICE_MS);
  }

  useEffect(() => () => {
    clearAutoSave();
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
  }, []);

  async function flush() {
    if (saving.current) {
      if (inFlight.current) await inFlight.current;
      return;
    }
    let task!: Promise<void>;
    task = (async () => {
      saving.current = true;
      try {
        let savedSeq = draftSeq.current;
        while (pending.current !== null) {
          const value = pending.current;
          pending.current = null;
          savedSeq = draftSeq.current;
          if (value === savedRef.current) continue;
          await onSaveRef.current(value);
          savedRef.current = value;
        }
        if (pending.current === null && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
          setDraft(null);
        }
      } catch {
        onErrorRef.current(true);
      } finally {
        saving.current = false;
        if (inFlight.current === task) inFlight.current = null;
      }
    })();
    inFlight.current = task;
    await task;
    if (pending.current !== null) await flush();
  }

  const flushRef = useRef<() => 'ok' | Promise<'ok'>>(() => 'ok');
  flushRef.current = () => {
    if (available && ready && draft !== null && valid && parsed !== savedRef.current) {
      clearAutoSave();
      pending.current = parsed;
      return flush().then(() => 'ok');
    }
    if (inFlight.current) {
      return inFlight.current.then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => flushRef.current()), []);

  function edit(raw: string) {
    draftSeq.current += 1;
    setDraft(raw);
    onError(false);
    clearRestored();
    clearAutoSave();
    const nextTrimmed = raw.trim();
    if (!/^\d+$/.test(nextTrimmed)) return;
    const value = Number(nextTrimmed);
    if (!Number.isInteger(value) || value < min || value > max) return;
    if (value === savedRef.current) return;
    autoSaveTimer.current = window.setTimeout(() => {
      autoSaveTimer.current = null;
      pending.current = value;
      void flush();
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
  }

  const noteId = `${id}-note`;

  return <>
    <div className="settings-field">
      <Icon className="clipboard-setting-icon" aria-hidden="true" />
      <div className="settings-shortcut-name">
        <label className="settings-field-content" htmlFor={id}>{label}</label>
        <SettingHintTip label={t('shortcutHintLabel').replace('{title}', label)} text={help} />
      </div>
      {available && ready ? <div className="settings-history-limit">
        <input id={id} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={3} className="settings-text-input"
          value={draft ?? String(saved)} aria-invalid={invalid || undefined}
          aria-describedby={invalid || restored ? noteId : undefined}
          aria-description={help}
          onFocus={() => { if (restored) clearRestored(); }}
          onChange={(event) => edit(event.target.value)}
          onBlur={() => {
            if (draft === null) return;
            clearAutoSave();
            if (!valid) {
              setDraft(null);
              showRestored();
            } else if (parsed === savedRef.current) {
              setDraft(null);
            } else {
              pending.current = parsed;
              void flush();
            }
          }}
          onKeyDown={(event) => {
            if (event.key === 'Escape') {
              clearAutoSave();
              setDraft(null);
              onError(false);
              clearRestored();
            } else if (event.key === 'Enter' && valid && parsed !== savedRef.current) {
              event.preventDefault();
              clearAutoSave();
              pending.current = parsed;
              void flush();
            } else if (
              (event.key === 'ArrowUp' || event.key === 'ArrowDown')
              && !event.shiftKey
              && !event.altKey
              && !event.ctrlKey
              && !event.metaKey
            ) {
              event.preventDefault();
              const base = valid ? parsed : savedRef.current;
              const next = Math.min(max, Math.max(min, base + (event.key === 'ArrowUp' ? 1 : -1)));
              edit(String(next));
            }
          }} />
        <span className="settings-input-unit">{unit}</span>
      </div> : <span className="settings-badge">—</span>}
    </div>
    {(invalid || restored) && <p id={noteId} className="clipboard-setting-note" role={invalid ? 'alert' : 'status'}>
      {formatNumberRangeNote(t, invalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', min, max)}
    </p>}
  </>;
}

export function ClipboardCaptureSizeLimits({ t, state, available, locale }: {
  t: Translate;
  state: OptionsState;
  available: boolean;
  locale: string;
}) {
  const [saveError, setSaveError] = useState(false);
  useEffect(() => { setSaveError(false); }, [locale]);
  const options = state.options;
  const maxTextSizeMb = options?.maxTextSizeMb ?? DEFAULT_MAX_TEXT_CAPTURE_MB;
  const maxImageSizeMb = options?.maxImageSizeMb ?? DEFAULT_MAX_IMAGE_CAPTURE_MB;

  async function saveTextLimit(value: number) {
    await invoke('clipboard_capture_limits_set', { maxTextSizeMb: value });
    state.setOptions((previous) => previous && { ...previous, maxTextSizeMb: value });
  }

  async function saveImageLimit(value: number) {
    await invoke('clipboard_capture_limits_set', { maxImageSizeMb: value });
    state.setOptions((previous) => previous && { ...previous, maxImageSizeMb: value });
  }

  return <div className="clipboard-capture-limits" data-disabled={!available || undefined}>
    <CaptureSizeLimitRow
      id="clipboard-max-text-size"
      icon={FileText}
      label={t('clipboardMaxTextSize')}
      help={t('clipboardMaxTextSizeHelp')}
      unit={t('storageUnitMb')}
      saved={maxTextSizeMb}
      min={MIN_TEXT_CAPTURE_MB}
      max={MAX_TEXT_CAPTURE_MB}
      available={available}
      ready={Boolean(options)}
      t={t}
      onSave={saveTextLimit}
      onError={setSaveError}
    />
    <CaptureSizeLimitRow
      id="clipboard-max-image-size"
      icon={Image}
      label={t('clipboardMaxImageSize')}
      help={t('clipboardMaxImageSizeHelp')}
      unit={t('storageUnitMb')}
      saved={maxImageSizeMb}
      min={MIN_IMAGE_CAPTURE_MB}
      max={MAX_IMAGE_CAPTURE_MB}
      available={available}
      ready={Boolean(options)}
      t={t}
      onSave={saveImageLimit}
      onError={setSaveError}
    />
    {saveError && <p className="clipboard-setting-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
  </div>;
}

export function ClipboardReuseSettings({ t, state, available, platformAvailable, storageUnavailable = false, locale }: {
  t: Translate; state: OptionsState; available?: boolean; platformAvailable: boolean; storageUnavailable?: boolean; locale: string;
}) {
  const [pasteFormatOpen, setPasteFormatOpen] = useState(false);
  const [savingField, setSavingField] = useState<'pasteFormat' | 'autoPreview' | 'linkPreview' | null>(null);
  const [behaviorError, setBehaviorError] = useState(false);
  const [delayDraft, setDelayDraft] = useState<string | null>(null);
  const [delayRestored, setDelayRestored] = useState(false);
  const behaviorPending = useRef(false);
  const delaySaving = useRef(false);
  const inFlightDelay = useRef<Promise<void> | null>(null);
  const pendingDelay = useRef<number | null>(null);
  const delayAutoSaveTimer = useRef<number | null>(null);
  const delayRestoreTimer = useRef<number | null>(null);
  const delayDraftSeq = useRef(0);
  const id = useId();
  const options = state.options;
  const canConfigurePreview = available ?? platformAvailable;
  const hoverPreviewEnabled = Boolean(options?.hoverPreviewEnabled);
  const linkPreviewEnabled = options?.linkPreviewEnabled !== false;
  const savedDelay = options?.hoverPreviewDelayMs ?? DEFAULT_HOVER_PREVIEW_DELAY_MS;
  const savedDelayRef = useRef(savedDelay);
  savedDelayRef.current = savedDelay;
  const trimmedDelay = delayDraft?.trim() ?? '';
  const parsedDelay = /^\d+$/.test(trimmedDelay) ? Number(trimmedDelay) : Number.NaN;
  const delayValid = Number.isInteger(parsedDelay) && parsedDelay >= 0 && parsedDelay <= MAX_HOVER_PREVIEW_DELAY_MS;
  const delayInvalid = delayDraft !== null && !delayValid;

  function clearDelayAutoSave() {
    if (delayAutoSaveTimer.current !== null) {
      window.clearTimeout(delayAutoSaveTimer.current);
      delayAutoSaveTimer.current = null;
    }
  }

  function clearDelayRestored() {
    if (delayRestoreTimer.current !== null) {
      window.clearTimeout(delayRestoreTimer.current);
      delayRestoreTimer.current = null;
    }
    setDelayRestored(false);
  }

  function showDelayRestored() {
    if (delayRestoreTimer.current !== null) {
      window.clearTimeout(delayRestoreTimer.current);
    }
    setDelayRestored(true);
    delayRestoreTimer.current = window.setTimeout(() => {
      delayRestoreTimer.current = null;
      setDelayRestored(false);
    }, RESTORED_NOTICE_MS);
  }

  useEffect(() => () => {
    clearDelayAutoSave();
    if (delayRestoreTimer.current !== null) {
      window.clearTimeout(delayRestoreTimer.current);
      delayRestoreTimer.current = null;
    }
  }, []);
  useEffect(() => { setPasteFormatOpen(false); }, [locale]);

  const delayFlushRef = useRef<() => 'ok' | Promise<'ok'>>(() => {
    if (delayDraft !== null && delayValid && parsedDelay !== savedDelayRef.current) {
      clearDelayAutoSave();
      pendingDelay.current = parsedDelay;
      return flushDelay().then(() => 'ok');
    }
    if (inFlightDelay.current) {
      return inFlightDelay.current.then(() => 'ok');
    }
    return 'ok';
  });
  delayFlushRef.current = () => {
    if (delayDraft !== null && delayValid && parsedDelay !== savedDelayRef.current) {
      clearDelayAutoSave();
      pendingDelay.current = parsedDelay;
      return flushDelay().then(() => 'ok');
    }
    if (inFlightDelay.current) {
      return inFlightDelay.current.then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => delayFlushRef.current()), []);

  async function flushDelay() {
    if (delaySaving.current) {
      if (inFlightDelay.current) await inFlightDelay.current;
      return;
    }
    let task!: Promise<void>;
    task = (async () => {
      delaySaving.current = true;
      try {
        let savedSeq = delayDraftSeq.current;
        while (pendingDelay.current !== null) {
          const value = pendingDelay.current;
          pendingDelay.current = null;
          savedSeq = delayDraftSeq.current;
          if (value === savedDelayRef.current) continue;
          await invoke('clipboard_behavior_set', { hoverPreviewDelayMs: value });
          savedDelayRef.current = value;
          state.setOptions((previous) => previous && { ...previous, hoverPreviewDelayMs: value });
        }
        if (pendingDelay.current === null && delayAutoSaveTimer.current === null && delayDraftSeq.current === savedSeq) {
          setDelayDraft(null);
        }
      } catch {
        setBehaviorError(true);
      } finally {
        delaySaving.current = false;
        if (inFlightDelay.current === task) inFlightDelay.current = null;
      }
    })();
    inFlightDelay.current = task;
    await task;
    if (pendingDelay.current !== null) await flushDelay();
  }

  function editDelay(raw: string) {
    delayDraftSeq.current += 1;
    setDelayDraft(raw);
    setBehaviorError(false);
    clearDelayRestored();
    clearDelayAutoSave();
    const trimmed = raw.trim();
    if (!/^\d+$/.test(trimmed)) return;
    const value = Number(trimmed);
    if (!Number.isInteger(value) || value < 0 || value > MAX_HOVER_PREVIEW_DELAY_MS) return;
    if (value === savedDelayRef.current) return;
    delayAutoSaveTimer.current = window.setTimeout(() => {
      delayAutoSaveTimer.current = null;
      pendingDelay.current = value;
      void flushDelay();
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
  }

  async function changeBehavior(
    field: 'pasteFormat' | 'autoPreview',
    next: { pasteAsPlainText: boolean } | { hoverPreviewEnabled: boolean },
  ) {
    if (!options || behaviorPending.current) return;
    if ('pasteAsPlainText' in next && next.pasteAsPlainText === options.pasteAsPlainText) return;
    if ('hoverPreviewEnabled' in next && next.hoverPreviewEnabled === Boolean(options.hoverPreviewEnabled)) return;
    behaviorPending.current = true;
    setSavingField(field);
    setBehaviorError(false);
    try {
      await invoke('clipboard_behavior_set', next);
      state.setOptions((previous) => previous && { ...previous, ...next });
      if ('hoverPreviewEnabled' in next && !next.hoverPreviewEnabled) {
        clearDelayAutoSave();
        clearDelayRestored();
        setDelayDraft(null);
      }
    } catch { setBehaviorError(true); }
    finally { behaviorPending.current = false; setSavingField(null); }
  }

  async function changeLinkPreview(enabled: boolean) {
    if (!options || behaviorPending.current) return;
    if (enabled === (options.linkPreviewEnabled !== false)) return;
    behaviorPending.current = true;
    setSavingField('linkPreview');
    setBehaviorError(false);
    try {
      await invoke('clipboard_link_preview_set', { enabled });
      state.setOptions((previous) => previous && { ...previous, linkPreviewEnabled: enabled });
    } catch { setBehaviorError(true); }
    finally { behaviorPending.current = false; setSavingField(null); }
  }

  const pasteFormats = [{ code: 'original', name: t('clipboardPasteOriginal') }, { code: 'plain', name: t('clipboardPastePlain') }];
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');
  const unavailable = <span className="settings-badge">{platformAvailable ? '—' : unavailableLabel}</span>;

  return <section aria-labelledby="clipboard-behavior-heading">
      <h2 id="clipboard-behavior-heading">{t('clipboardBehavior')}</h2>
      <div className="settings-group">
        <Setting label={t('clipboardPasteFormat')} hint={t('clipboardPasteFormatHelp')} t={t}>
          {platformAvailable && options ? <div className="clipboard-picker" data-pending={savingField === 'pasteFormat' || undefined}>
            <SearchableDropdown value={options.pasteAsPlainText ? 'plain' : 'original'} label={t('clipboardPasteFormat')} items={pasteFormats} t={t} settings searchable={false} description={t('clipboardPasteFormatHelp')} side="top" menuWidth={218}
              open={pasteFormatOpen} onOpenChange={(next) => { if (!next || !behaviorPending.current) setPasteFormatOpen(next); }}
              onChange={(value) => void changeBehavior('pasteFormat', { pasteAsPlainText: value === 'plain' })} />
          </div> : unavailable}
        </Setting>
        <div className="settings-field">
          <div className="settings-shortcut-name">
            <span id={`${id}-link-preview-label`} className="settings-field-content">{t('clipboardLinkPreviews')}</span>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardLinkPreviews'))} text={t('clipboardLinkPreviewsHelp')} />
          </div>
          {canConfigurePreview && options
            ? <input id={`${id}-link-preview`} type="checkbox" className="settings-checkbox clipboard-behavior-checkbox" aria-labelledby={`${id}-link-preview-label`}
              aria-description={t('clipboardLinkPreviewsHelp')} checked={linkPreviewEnabled} aria-disabled={savingField === 'linkPreview' || undefined}
              onChange={(event) => { if (!behaviorPending.current) void changeLinkPreview(event.target.checked); }} />
            : <span className="settings-badge">{canConfigurePreview ? '—' : unavailableLabel}</span>}
        </div>
        <div className="settings-field">
          <span id={`${id}-auto-preview-label`} className="settings-field-content">{t('clipboardAutoPreview')}</span>
          {canConfigurePreview && options
            ? <input id={`${id}-auto-preview`} type="checkbox" className="settings-checkbox clipboard-behavior-checkbox" aria-labelledby={`${id}-auto-preview-label`}
              aria-description={t('clipboardAutoPreviewHelp')} checked={hoverPreviewEnabled} aria-disabled={savingField === 'autoPreview' || undefined}
              onChange={(event) => { if (!behaviorPending.current) void changeBehavior('autoPreview', { hoverPreviewEnabled: event.target.checked }); }} />
            : <span className="settings-badge">{canConfigurePreview ? '—' : unavailableLabel}</span>}
        </div>
        <div className="settings-field settings-preview-delay" data-disabled={canConfigurePreview && options && !hoverPreviewEnabled || undefined}>
          <div className="settings-shortcut-name">
            <label className="settings-field-content" htmlFor={`${id}-preview-delay`}>{t('clipboardPreviewDelay')}</label>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardPreviewDelay'))} text={t('clipboardPreviewDelayHelp')} />
          </div>
          {canConfigurePreview && options ? <div className="settings-history-limit">
            <input id={`${id}-preview-delay`} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={5} className="settings-text-input"
              value={delayDraft ?? String(savedDelay)} disabled={!hoverPreviewEnabled}
              aria-invalid={delayInvalid || undefined}
              aria-describedby={delayInvalid || delayRestored ? `${id}-preview-delay-note` : undefined}
              aria-description={t('clipboardPreviewDelayHelp')}
              onFocus={() => { if (delayRestored) clearDelayRestored(); }}
              onChange={(event) => editDelay(event.target.value)}
              onBlur={() => {
                if (delayDraft === null) return;
                clearDelayAutoSave();
                if (!delayValid) {
                  setDelayDraft(null);
                  showDelayRestored();
                } else if (parsedDelay === savedDelayRef.current) {
                  setDelayDraft(null);
                } else {
                  pendingDelay.current = parsedDelay;
                  void flushDelay();
                }
              }}
              onKeyDown={(event) => {
                if (event.key === 'Escape') {
                  clearDelayAutoSave();
                  setDelayDraft(null);
                  setBehaviorError(false);
                  clearDelayRestored();
                } else if (event.key === 'Enter' && delayValid && parsedDelay !== savedDelayRef.current) {
                  event.preventDefault();
                  clearDelayAutoSave();
                  pendingDelay.current = parsedDelay;
                  void flushDelay();
                } else if (
                  (event.key === 'ArrowUp' || event.key === 'ArrowDown')
                  && !event.shiftKey
                  && !event.altKey
                  && !event.ctrlKey
                  && !event.metaKey
                ) {
                  event.preventDefault();
                  const base = delayValid ? parsedDelay : savedDelayRef.current;
                  const next = Math.min(
                    MAX_HOVER_PREVIEW_DELAY_MS,
                    Math.max(0, base + (event.key === 'ArrowUp' ? 1 : -1)),
                  );
                  editDelay(String(next));
                }
              }} />
            <span className="settings-input-unit">ms</span>
          </div> : <span className="settings-badge">{canConfigurePreview ? '—' : unavailableLabel}</span>}
        </div>
        {(delayInvalid || delayRestored) && <p id={`${id}-preview-delay-note`} className="clipboard-setting-note" role={delayInvalid ? 'alert' : 'status'}>
          {formatNumberRangeNote(t, delayInvalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', 0, MAX_HOVER_PREVIEW_DELAY_MS)}
        </p>}
        {behaviorError && <p className="clipboard-setting-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
      </div>
    </section>;
}
