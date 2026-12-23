import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { AppWindow, Plus, RotateCcw, Trash2, X } from 'lucide-react';
import type { ViewProps } from '../App';
import { useSegmentedGlide } from '../shared/useSegmentedGlide';
import {
  DEFAULT_IGNORED_PASTEBOARD_TYPES,
  type OptionsState,
  useClipboardOptions,
} from './ClipboardOptions';
import { flushSettingsBeforeClose, registerSettingsFlush } from './autoSave';
import { SettingsHelpTip, SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import { errorCode } from './ShortcutCapture';

export type IgnoreSubTab = 'apps' | 'types' | 'regex';

function isRuleFormatError(err: unknown) {
  const code = errorCode(err);
  return code === 'clipboard_invalid_pasteboard_type'
    || code === 'clipboard_invalid_regex';
}

function ExcludedAppIcon({ url }: { url?: string }) {
  const [failed, setFailed] = useState<string>();
  return url && url !== failed
    ? <img className="clipboard-excluded-icon" src={url} alt="" onError={() => setFailed(url)} />
    : <AppWindow className="clipboard-excluded-icon clipboard-icon-fallback" aria-hidden="true" />;
}

function IgnoreRulePanel({
  settingKey,
  headingId,
  heading,
  helpTip,
  emptyText,
  addLabel,
  cancelLabel,
  submitLabel,
  resetLabel,
  resetDisabled,
  placeholder,
  items,
  removeLabel,
  editLabel,
  open,
  onOpenChange,
  draft,
  onDraftChange,
  invalid,
  onClearInvalid,
  ready,
  busy,
  onSubmit,
  onEdit,
  onRemove,
  onReset,
}: {
  settingKey: string;
  headingId: string;
  heading: string;
  helpTip?: string;
  emptyText: string;
  addLabel: string;
  cancelLabel: string;
  submitLabel: string;
  resetLabel?: string;
  resetDisabled?: boolean;
  placeholder: string;
  items: string[];
  removeLabel: (value: string) => string;
  editLabel: (value: string) => string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  draft: string;
  onDraftChange: (value: string) => void;
  invalid: boolean;
  onClearInvalid: () => void;
  ready: boolean;
  busy: boolean;
  onSubmit: () => Promise<boolean>;
  onEdit: (oldValue: string, nextValue: string) => Promise<boolean>;
  onRemove: (value: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) => Promise<void>;
  onReset?: () => Promise<void>;
}) {
  const addButton = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const editInputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const restoreEditFocus = useRef<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState('');

  function cancelEdit() {
    onClearInvalid();
    setEditing(null);
    setEditDraft('');
  }

  useEffect(() => {
    if (open) inputRef.current?.focus({ preventScroll: true });
  }, [open]);

  useEffect(() => {
    if (editing !== null) {
      editInputRef.current?.focus({ preventScroll: true });
      editInputRef.current?.select();
    } else if (restoreEditFocus.current) {
      const targetValue = restoreEditFocus.current;
      restoreEditFocus.current = null;
      const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>('.clipboard-rule-edit-trigger');
      const match = buttons ? Array.from(buttons).find((btn) => btn.dataset.ruleValue === targetValue) : null;
      (match ?? addButton.current)?.focus({ preventScroll: true });
    }
  }, [editing]);

  useEffect(() => {
    if (editing !== null && !items.includes(editing)) {
      setEditing(null);
      setEditDraft('');
    }
  }, [items, editing]);

  function close(restoreFocus = false) {
    onOpenChange(false);
    if (restoreFocus) addButton.current?.focus({ preventScroll: true });
  }

  const inFlightEdit = useRef<Promise<boolean> | null>(null);

  async function saveEdit(restoreFocus = true): Promise<boolean> {
    const target = editing;
    if (target === null) return false;
    const shouldRestoreFocus = restoreFocus && document.activeElement === editInputRef.current;
    const trimmed = editDraft.trim();
    if (!trimmed || trimmed === target) {
      onClearInvalid();
      if (shouldRestoreFocus) restoreEditFocus.current = target;
      setEditing((current) => (current === target ? null : current));
      setEditDraft('');
      return true;
    }
    let task!: Promise<boolean>;
    task = (async () => {
      const saved = await onEdit(target, editDraft);
      if (saved) {
        if (shouldRestoreFocus) restoreEditFocus.current = trimmed;
        setEditing((current) => (current === target ? null : current));
        setEditDraft('');
      }
      return saved;
    })();
    inFlightEdit.current = task;
    try {
      return await task;
    } finally {
      if (inFlightEdit.current === task) inFlightEdit.current = null;
    }
  }

  const editFlushRef = useRef<() => 'ok' | 'blocked' | Promise<'ok' | 'blocked'>>(() => 'ok');
  editFlushRef.current = () => {
    if (inFlightEdit.current) return inFlightEdit.current.then((ok) => (ok ? 'ok' : 'blocked'));
    if (editing !== null && editDraft.trim() && editDraft.trim() !== editing) {
      return saveEdit(false).then((ok) => (ok ? 'ok' : 'blocked'));
    }
    if (open && draft.trim()) {
      return onSubmit().then((ok) => (ok ? 'ok' : 'blocked'));
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => editFlushRef.current()), []);

  const toggleButton = <button
    type="button"
    ref={addButton}
    className="settings-action settings-icon-only clipboard-ignore-add"
    aria-label={open ? cancelLabel : addLabel}
    aria-expanded={open}
    disabled={!ready}
    aria-disabled={busy || undefined}
    onMouseDown={(event) => { event.preventDefault(); }}
    onClick={() => {
      if (busy) return;
      if (editing !== null && editDraft.trim() && editDraft.trim() !== editing) {
        void saveEdit(false).then((saved) => {
          if (!saved) cancelEdit();
          onOpenChange(!open);
        });
        return;
      }
      cancelEdit();
      onOpenChange(!open);
    }}
  >
    {open ? <X aria-hidden="true" /> : <Plus aria-hidden="true" />}
  </button>;

  return <div className="settings-group settings-ignore-card settings-search-row" data-setting-key={settingKey}>
    <div className="settings-field clipboard-ignore-row">
      <div className="settings-field-main">
        <div className="settings-field-label-row">
          <span id={headingId} className="settings-field-content">{heading}</span>
          {helpTip && <SettingsHelpTip text={helpTip} />}
        </div>
      </div>
      <div className="settings-field-actions">
        {onReset && (
          <button
            type="button"
            className="settings-action settings-icon-only settings-section-reset"
            aria-label={resetLabel}
            disabled={!ready || resetDisabled}
            aria-disabled={busy || undefined}
            onMouseDown={(event) => { event.preventDefault(); }}
            onClick={() => {
              if (busy) return;
              cancelEdit();
              void onReset();
            }}
          >
            <RotateCcw aria-hidden="true" />
          </button>
        )}
        {toggleButton}
      </div>
    </div>

    {open && (
      <form
        className="settings-rule-composer"
        onSubmit={(event) => {
          event.preventDefault();
          void onSubmit().then((added) => {
            if (added) close(true);
          });
        }}
        onBlur={(event) => {
          if (busy || draft.trim() || invalid) return;
          const next = event.relatedTarget as Node | null;
          if (!event.currentTarget.contains(next) && next !== addButton.current) close();
        }}
      >
        <input
          ref={inputRef}
          type="text"
          className="settings-text-input settings-rule-input"
          value={draft}
          disabled={!ready}
          readOnly={busy}
          spellCheck={false}
          autoComplete="off"
          aria-label={heading}
          aria-invalid={invalid || undefined}
          placeholder={placeholder}
          onChange={(event) => onDraftChange(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Escape') {
              event.preventDefault();
              event.stopPropagation();
              close(true);
            }
          }}
        />
        <button
          type="submit"
          className="settings-action settings-icon-only settings-rule-submit"
          aria-label={submitLabel}
          disabled={!ready || !draft.trim()}
          aria-disabled={busy || undefined}
        >
          <Plus aria-hidden="true" />
        </button>
      </form>
    )}

    {items.length > 0 ? (
      <ul ref={listRef} className="settings-rule-list" role="list" aria-labelledby={headingId}>
        {items.map((value) => {
          const remove = removeLabel(value);
          if (editing === value) {
            return <li className="settings-rule-row settings-rule-row-editing" key={value}>
              <form className="settings-rule-inline-editor" onSubmit={(event) => { event.preventDefault(); void saveEdit(true); }}>
                <input
                  ref={editInputRef}
                  type="text"
                  className="settings-text-input settings-rule-edit-input"
                  value={editDraft}
                  disabled={!ready}
                  readOnly={busy}
                  spellCheck={false}
                  autoComplete="off"
                  aria-label={editLabel(value)}
                  aria-invalid={invalid || undefined}
                  onChange={(event) => { setEditDraft(event.target.value); onClearInvalid(); }}
                  onBlur={() => {
                    if (busy) return;
                    const trimmed = editDraft.trim();
                    if (!trimmed || trimmed === editing) {
                      cancelEdit();
                    } else {
                      void saveEdit(false);
                    }
                  }}
                  onKeyDown={(event) => {
                    if (event.key === 'Escape') {
                      event.preventDefault();
                      event.stopPropagation();
                      restoreEditFocus.current = value;
                      cancelEdit();
                    }
                  }}
                />
              </form>
            </li>;
          }
          return <li className="settings-rule-row" key={value}>
            <button
              type="button"
              data-rule-value={value}
              className="clipboard-rule-edit-trigger settings-rule-value-btn"
              aria-label={editLabel(value)}
              disabled={!ready}
              aria-disabled={busy || undefined}
              onMouseDown={(event) => { if (editing !== null) event.preventDefault(); }}
              onClick={() => {
                if (busy) return;
                if (editing !== null && editing !== value && editDraft.trim() && editDraft.trim() !== editing) {
                  void saveEdit(false).then(() => {
                    onOpenChange(false);
                    onClearInvalid();
                    setEditing(value);
                    setEditDraft(value);
                  });
                  return;
                }
                onOpenChange(false);
                onClearInvalid();
                setEditing(value);
                setEditDraft(value);
              }}
            >
              <code className="settings-rule-code">{value}</code>
            </button>
            <button
              type="button"
              aria-disabled={busy || undefined}
              className="settings-action settings-icon-only settings-rule-remove"
              aria-label={remove}
              onMouseDown={(event) => { if (editing !== null) event.preventDefault(); }}
              onClick={(event) => {
                if (busy) return;
                const trigger = event.currentTarget;
                if (editing !== null && editDraft.trim() && editDraft.trim() !== editing) {
                  void saveEdit(false).then(() => {
                    cancelEdit();
                    void onRemove(value, trigger, addButton.current);
                  });
                  return;
                }
                if (editing !== null) cancelEdit();
                else onClearInvalid();
                void onRemove(value, trigger, addButton.current);
              }}
            >
              <Trash2 aria-hidden="true" />
            </button>
          </li>;
        })}
      </ul>
    ) : (
      <div className="settings-rule-empty">{emptyText}</div>
    )}
  </div>;
}

function IgnoreAppsPanel({
  t,
  state,
}: {
  t: ViewProps['t'];
  state: OptionsState;
}) {
  const toast = useSettingsToast();
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const add = useRef<HTMLButtonElement>(null);
  const apps = state.options?.excludedApps;

  async function changeApp(bundleId?: string, trigger?: HTMLButtonElement) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    try {
      const next = bundleId
        ? await invoke<typeof apps>('clipboard_excluded_app_remove', { bundleId })
        : await invoke<typeof apps | null>('clipboard_excluded_app_pick');
      if (next) {
        if (trigger && trigger === document.activeElement) add.current?.focus({ preventScroll: true });
        state.setOptions((previous) => previous && { ...previous, excludedApps: next });
      }
    } catch (err) {
      if (errorCode(err) === 'clipboard_exclusions_full') toast.error(t('clipboardExclusionsFull'));
      else toast.error(t('clipboardManageAppsFailed'));
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }

  return <div className="settings-group settings-ignore-card settings-search-row" data-setting-key="clipboard.excludedApps">
    <div className="settings-field clipboard-ignore-row">
      <div className="settings-field-main">
        <span id="clipboard-excluded-heading" className="settings-field-content">{t('ignoreTabApps')}</span>
      </div>
      <button
        type="button"
        ref={add}
        className="settings-action settings-icon-only clipboard-ignore-add"
        disabled={!apps}
        aria-disabled={busy || undefined}
        aria-label={t('clipboardAddApp')}
        onClick={() => void changeApp()}
      >
        <Plus aria-hidden="true" />
      </button>
    </div>

    {apps && apps.length > 0 ? (
      <ul className="settings-rule-list" role="list" aria-labelledby="clipboard-excluded-heading">
        {apps.map(({ bundleId, name, iconDataUrl }) => {
          const duplicate = apps.some((app) => app.bundleId !== bundleId && app.name === name);
          const identity = duplicate ? `${name} (${bundleId})` : name;
          const remove = t('clipboardRemoveApp').replace('{app}', identity);
          return <li className="settings-rule-row" key={bundleId}>
            <div className="settings-rule-app-info">
              <ExcludedAppIcon url={iconDataUrl} />
              <span className="settings-rule-app-name">{name}</span>
              {duplicate && <span className="settings-rule-app-bundle">{bundleId}</span>}
            </div>
            <button
              type="button"
              aria-disabled={busy || undefined}
              className="settings-action settings-icon-only settings-rule-remove"
              aria-label={remove}
              onClick={(event) => void changeApp(bundleId, event.currentTarget)}
            >
              <Trash2 aria-hidden="true" />
            </button>
          </li>;
        })}
      </ul>
    ) : (
      <div className="settings-rule-empty">{t('ignoreAppsEmpty')}</div>
    )}
  </div>;
}

export function IgnoreTabSettings({
  t,
  snapshot,
  native,
  activity,
  initialSubTab = 'apps',
}: Pick<ViewProps, 't' | 'snapshot' | 'native'> & Partial<Pick<ViewProps, 'activity'>> & {
  initialSubTab?: IgnoreSubTab;
}) {
  const toast = useSettingsToast();
  const [subTab, setSubTab] = useState<IgnoreSubTab>(initialSubTab);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const canManage = native && !snapshot.storageError;
  const canCapture = canManage && snapshot.capabilities.clipboardWrite;
  const storageUnavailable = Boolean(snapshot.storageError);
  const state = useClipboardOptions(canManage, activity);

  const ignoredTypes = state.options?.ignoredPasteboardTypes ?? [];
  const ignoredRegexps = state.options?.ignoredRegexps ?? [];
  const isDefaultIgnoredTypes = ignoredTypes.length === DEFAULT_IGNORED_PASTEBOARD_TYPES.length
    && DEFAULT_IGNORED_PASTEBOARD_TYPES.every((item) => ignoredTypes.includes(item));

  const [typeOpen, setTypeOpen] = useState(false);
  const [typeDraft, setTypeDraft] = useState('');
  const [typeInvalid, setTypeInvalid] = useState(false);
  const [regexOpen, setRegexOpen] = useState(false);
  const [regexDraft, setRegexDraft] = useState('');
  const [regexInvalid, setRegexInvalid] = useState(false);

  useEffect(() => {
    setSubTab(initialSubTab);
  }, [initialSubTab]);

  function handleRuleError(
    err: unknown,
    setInvalid: (value: boolean) => void,
    invalidKey: 'clipboardInvalidPasteboardType' | 'clipboardInvalidRegex',
    candidateValue?: string,
  ) {
    if (errorCode(err) === 'clipboard_exclusions_full') toast.error(t('clipboardExclusionsFull'));
    else if (isRuleFormatError(err)) {
      setInvalid(true);
      if (invalidKey === 'clipboardInvalidRegex' && candidateValue && new TextEncoder().encode(candidateValue).length > 512) {
        toast.error(t('clipboardRegexTooLong'));
      } else {
        toast.error(t(invalidKey));
      }
    } else toast.error(t('clipboardSettingsSaveFailed'));
  }

  async function submitType() {
    if (pending.current || !state.options) return false;
    const value = typeDraft.trim();
    if (!value) return false;
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_add', { pasteboardType: value });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      setTypeDraft('');
      return true;
    } catch (err) {
      handleRuleError(err, setTypeInvalid, 'clipboardInvalidPasteboardType');
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  async function updateType(oldPasteboardType: string, nextValue: string) {
    if (pending.current || !state.options) return false;
    const value = nextValue.trim();
    if (!value) {
      setTypeInvalid(true);
      toast.error(t('clipboardInvalidPasteboardType'));
      return false;
    }
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_update', { oldPasteboardType, newPasteboardType: value });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      return true;
    } catch (err) {
      handleRuleError(err, setTypeInvalid, 'clipboardInvalidPasteboardType');
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  async function removeType(pasteboardType: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_remove', { pasteboardType });
      if (trigger && trigger === document.activeElement) fallback?.focus({ preventScroll: true });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
    } catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { pending.current = false; setBusy(false); }
  }

  async function resetTypes() {
    if (pending.current || !state.options) return;
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_types_reset');
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      setTypeOpen(false);
      setTypeDraft('');
      toast.success(t('settingsResetDone'));
    } catch { toast.error(t('settingsResetFailed')); }
    finally { pending.current = false; setBusy(false); }
  }

  async function submitRegex() {
    if (pending.current || !state.options) return false;
    if (!regexDraft.trim()) return false;
    pending.current = true;
    setBusy(true);
    setRegexInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_regex_add', { pattern: regexDraft });
      state.setOptions((previous) => previous && { ...previous, ignoredRegexps: next });
      setRegexDraft('');
      return true;
    } catch (err) {
      handleRuleError(err, setRegexInvalid, 'clipboardInvalidRegex', regexDraft);
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  async function updateRegex(oldPattern: string, nextValue: string) {
    if (pending.current || !state.options) return false;
    if (!nextValue.trim()) {
      setRegexInvalid(true);
      toast.error(t('clipboardInvalidRegex'));
      return false;
    }
    pending.current = true;
    setBusy(true);
    setRegexInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_regex_update', { oldPattern, newPattern: nextValue });
      state.setOptions((previous) => previous && { ...previous, ignoredRegexps: next });
      return true;
    } catch (err) {
      handleRuleError(err, setRegexInvalid, 'clipboardInvalidRegex', nextValue);
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  async function removeRegex(pattern: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setRegexInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_regex_remove', { pattern });
      if (trigger && trigger === document.activeElement) fallback?.focus({ preventScroll: true });
      state.setOptions((previous) => previous && { ...previous, ignoredRegexps: next });
    } catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { pending.current = false; setBusy(false); }
  }

  const segmentTabs: readonly { id: IgnoreSubTab; labelKey: 'ignoreTabApps' | 'ignoreTabTypes' | 'ignoreTabRegex' }[] = [
    { id: 'apps', labelKey: 'ignoreTabApps' },
    { id: 'types', labelKey: 'ignoreTabTypes' },
    { id: 'regex', labelKey: 'ignoreTabRegex' },
  ];
  const segmentRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const subTabIndex = Math.max(0, segmentTabs.findIndex((tab) => tab.id === subTab));
  const subTabGlide = useSegmentedGlide(subTabIndex);
  const switchSubTab = (next: IgnoreSubTab, focusTab = false) => {
    if (next === subTab) return;
    const result = flushSettingsBeforeClose('navigate');
    const commit = () => {
      setSubTab(next);
      if (focusTab) {
        const nextIndex = segmentTabs.findIndex((tab) => tab.id === next);
        segmentRefs.current[nextIndex]?.focus({ preventScroll: true });
      }
    };
    if (result === 'ok') { commit(); return; }
    if (result === 'blocked') return;
    void result.then((outcome) => { if (outcome === 'ok') commit(); });
  };

  let body: ReactNode = null;
  if (!canCapture) {
    body = <p className="settings-callout">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</p>;
  } else if (subTab === 'apps') {
    body = <IgnoreAppsPanel t={t} state={state} />;
  } else if (subTab === 'types') {
    body = <IgnoreRulePanel
      settingKey="clipboard.ignoredTypes"
      headingId="clipboard-ignored-types-heading"
      heading={t('ignoreTabTypes')}
      helpTip={t('clipboardIgnoredTypesNote')}
      emptyText={t('ignoreTypesEmpty')}
      addLabel={t('clipboardAddType')}
      cancelLabel={t('clipboardCancel')}
      submitLabel={t('clipboardAddRule')}
      resetLabel={t('clipboardResetTypes')}
      resetDisabled={isDefaultIgnoredTypes}
      placeholder={t('clipboardIgnoredTypesPlaceholder')}
      items={ignoredTypes}
      removeLabel={(value) => t('clipboardRemoveType').replace('{type}', value)}
      editLabel={(value) => t('clipboardEditType').replace('{type}', value)}
      open={typeOpen}
      onOpenChange={(next) => { setTypeOpen(next); if (!next) { setTypeDraft(''); setTypeInvalid(false); } }}
      draft={typeDraft}
      onDraftChange={(value) => { setTypeDraft(value); setTypeInvalid(false); }}
      invalid={typeInvalid}
      onClearInvalid={() => setTypeInvalid(false)}
      ready={Boolean(state.options)}
      busy={busy}
      onSubmit={submitType}
      onEdit={updateType}
      onRemove={removeType}
      onReset={resetTypes}
    />;
  } else {
    body = <IgnoreRulePanel
      settingKey="clipboard.ignoredRegex"
      headingId="clipboard-ignored-regex-heading"
      heading={t('ignoreTabRegex')}
      helpTip={t('clipboardIgnoredRegexNote')}
      emptyText={t('ignoreRegexEmpty')}
      addLabel={t('clipboardAddRegex')}
      cancelLabel={t('clipboardCancel')}
      submitLabel={t('clipboardAddRule')}
      placeholder={t('clipboardIgnoredRegexPlaceholder')}
      items={ignoredRegexps}
      removeLabel={(value) => t('clipboardRemoveRegex').replace('{pattern}', value)}
      editLabel={(value) => t('clipboardEditRegex').replace('{pattern}', value)}
      open={regexOpen}
      onOpenChange={(next) => { setRegexOpen(next); if (!next) { setRegexDraft(''); setRegexInvalid(false); } }}
      draft={regexDraft}
      onDraftChange={(value) => { setRegexDraft(value); setRegexInvalid(false); }}
      invalid={regexInvalid}
      onClearInvalid={() => setRegexInvalid(false)}
      ready={Boolean(state.options)}
      busy={busy}
      onSubmit={submitRegex}
      onEdit={updateRegex}
      onRemove={removeRegex}
    />;
  }

  return <div className="settings-sections clipboard-settings">
    {state.loadError && <SettingsWarningBanner
      role="alert"
      standalone
      message={t('clipboardSettingsLoadFailed')}
      action={<button type="button" className="settings-action" onClick={state.retry}>{t('retry')}</button>}
    />}

    {canCapture ? <>
      <div
        className="settings-segmented"
        data-sliding="true"
        role="tablist"
        aria-label={t('ignorePage')}
        style={{ '--seg-count': String(segmentTabs.length), '--seg-index': String(subTabIndex) } as CSSProperties}
      >
        <span className="settings-segmented-thumb" aria-hidden="true">
          <span
            key={subTabGlide}
            className={subTabGlide > 0 ? 'settings-segmented-thumb-body is-gliding' : 'settings-segmented-thumb-body'}
          />
        </span>
        {segmentTabs.map((tab, index) => (
          <button
            key={tab.id}
            id={`ignore-tab-${tab.id}`}
            ref={(node) => { segmentRefs.current[index] = node; }}
            type="button"
            role="tab"
            className="settings-segmented-btn"
            aria-selected={subTab === tab.id}
            aria-controls={`ignore-panel-${tab.id}`}
            tabIndex={subTab === tab.id ? 0 : -1}
            onClick={() => switchSubTab(tab.id)}
            onKeyDown={(event) => {
              if (event.key !== 'ArrowRight' && event.key !== 'ArrowLeft') return;
              event.preventDefault();
              const delta = event.key === 'ArrowRight' ? 1 : -1;
              const nextIndex = (index + delta + segmentTabs.length) % segmentTabs.length;
              switchSubTab(segmentTabs[nextIndex].id, true);
            }}
          >
            {t(tab.labelKey)}
          </button>
        ))}
      </div>

      <div id={`ignore-panel-${subTab}`} role="tabpanel" aria-labelledby={`ignore-tab-${subTab}`}>
        {body}
      </div>
    </> : body}
  </div>;
}
