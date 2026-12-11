import type { ReactNode } from 'react';
import { createContext, useCallback, useContext, useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { AppWindow, X } from 'lucide-react';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import type { ViewProps } from '../App';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import type { ClipboardBehaviorSetParams, SettingsSectionId, WindowPositionMode } from '../shared/contracts';
import { defaultClipboardSearch, type ClipboardSearchOptions } from '../shared/clipboardSearch';
import {
  DEFAULT_CLIPBOARD_IMAGE_HEIGHT,
  DEFAULT_DELETE_CONFIRM_POLICY,
  DEFAULT_HOVER_PREVIEW_DELAY_MS,
  DEFAULT_LEFT_CLICK_ACTION,
  DEFAULT_MAX_IMAGE_CAPTURE_MB,
  DEFAULT_MAX_TEXT_CAPTURE_MB,
  DEFAULT_MIDDLE_CLICK_ACTION,
  MAX_CLIPBOARD_IMAGE_HEIGHT,
  MAX_HOVER_PREVIEW_DELAY_MS,
  MAX_IMAGE_CAPTURE_MB,
  MAX_TEXT_CAPTURE_MB,
  MIN_CLIPBOARD_IMAGE_HEIGHT,
  MIN_IMAGE_CAPTURE_MB,
  MIN_TEXT_CAPTURE_MB,
  normalizeClipboardLeftClickAction,
  normalizeClipboardMiddleClickAction,
  normalizeDeleteConfirmPolicy,
  type ClipboardControls,
  type ClipboardLeftClickAction,
  type ClipboardMiddleClickAction,
  type DeleteConfirmPolicy,
  type RecordsOpenFocus,
} from '../shared/clipboardShortcuts';
import type { Translate } from '../shared/i18n';
import { ClipboardSearchRuleRow } from './ClipboardSearchSettings';
import { SettingsField, SettingsWarningBanner, windowPositionItems } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import { errorCode } from './ShortcutCapture';
import {
  formatOutOfRange,
  registerSettingsFlush,
  useAutoSaveNumberSetting,
} from './autoSave';

type ExcludedApp = { bundleId: string; name: string; iconDataUrl?: string };
export type ClipboardOptionsData = {
  excludedApps: ExcludedApp[];
  ignoredPasteboardTypes?: string[];
  ignoredRegexps?: string[];
  ignoreSecrets?: boolean;
  pasteAsPlainText: boolean;
  leftClickAction?: ClipboardLeftClickAction;
  middleClickAction?: ClipboardMiddleClickAction;
  hoverPreviewEnabled?: boolean;
  hoverPreviewDelayMs?: number;
  linkPreviewEnabled?: boolean;
  autoImageOcr?: boolean;
  promoteOnPaste?: boolean;
  deleteConfirmPolicy?: DeleteConfirmPolicy;
  keepSearchOnHide?: boolean;
  keepFilterOnHide?: boolean;
  showInvisibleCharacters?: boolean;
  maxTextSizeMb?: number;
  maxImageSizeMb?: number;
};
export const DEFAULT_IGNORED_PASTEBOARD_TYPES = [
  'Pasteboard generator type',
  'com.agilebits.onepassword',
  'com.typeit4me.clipping',
  'de.petermaurer.TransientPasteboardType',
  'net.antelle.keeweb',
  'com.apple.is-remote-clipboard',
] as const;

function controlsOptionsPatch(controls: ClipboardControls): Partial<ClipboardOptionsData> {
  return {
    ...(controls.leftClickAction !== undefined ? { leftClickAction: controls.leftClickAction } : {}),
    ...(controls.middleClickAction !== undefined ? { middleClickAction: controls.middleClickAction } : {}),
    ...(controls.hoverPreviewEnabled !== undefined ? { hoverPreviewEnabled: controls.hoverPreviewEnabled } : {}),
    ...(controls.hoverPreviewDelayMs !== undefined ? { hoverPreviewDelayMs: controls.hoverPreviewDelayMs } : {}),
    ...(controls.linkPreviewEnabled !== undefined ? { linkPreviewEnabled: controls.linkPreviewEnabled } : {}),
    ...(controls.autoImageOcr !== undefined ? { autoImageOcr: controls.autoImageOcr } : {}),
    ...(controls.promoteOnPaste !== undefined ? { promoteOnPaste: controls.promoteOnPaste } : {}),
    ...(controls.deleteConfirmPolicy !== undefined ? { deleteConfirmPolicy: controls.deleteConfirmPolicy } : {}),
    ...(controls.keepSearchOnHide !== undefined ? { keepSearchOnHide: controls.keepSearchOnHide } : {}),
    ...(controls.keepFilterOnHide !== undefined ? { keepFilterOnHide: controls.keepFilterOnHide } : {}),
    ...(controls.showInvisibleCharacters !== undefined ? { showInvisibleCharacters: controls.showInvisibleCharacters } : {}),
  };
}

export function SectionResetAction({
  t,
  section,
  disabled = false,
  onAfterReset,
  onError,
}: {
  t: Translate;
  section: SettingsSectionId;
  disabled?: boolean;
  onAfterReset?: () => void | Promise<void>;
  onError?: () => void;
}) {
  const toast = useSettingsToast();
  const [resetting, setResetting] = useState(false);
  const pending = useRef(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  async function reset() {
    if (pending.current || disabled) return;
    pending.current = true;
    setResetting(true);
    try {
      await invoke('settings_section_reset', { section });
      await onAfterReset?.();
      toast.success(t('settingsResetDone'));
    } catch {
      if (mounted.current) onError?.();
    } finally {
      pending.current = false;
      if (mounted.current) setResetting(false);
    }
  }

  return <button
    type="button"
    className="settings-action settings-section-reset"
    disabled={disabled}
    aria-disabled={resetting || undefined}
    onClick={() => {
      if (!pending.current && !resetting) void reset();
    }}
  >
    {t('settingsResetSection')}
  </button>;
}

export interface ClipboardOptionsCache {
  current?: ClipboardOptionsData;
}

export const ClipboardOptionsCacheContext = createContext<ClipboardOptionsCache | null>(null);

export function useClipboardOptions(available: boolean, activity?: ActivityTracker) {
  const cache = useContext(ClipboardOptionsCacheContext);
  const [options, setOptionsState] = useState<ClipboardOptionsData | undefined>(() => (available ? cache?.current : undefined));
  const [loadError, setLoadError] = useState(false);
  const [revision, reload] = useState(0);
  const [silentRevision, silentReload] = useState(0);
  const activityRef = useRef(activity);
  activityRef.current = activity;
  const requestSeq = useRef(0);
  const latestControlsRef = useRef<Partial<ClipboardOptionsData> | null>(null);
  const lastRevisionRef = useRef(revision);

  const setOptions = useCallback((
    updater: ClipboardOptionsData | undefined | ((previous: ClipboardOptionsData | undefined) => ClipboardOptionsData | undefined),
  ) => {
    setOptionsState((previous) => {
      const next = typeof updater === 'function' ? updater(previous) : updater;
      if (cache) cache.current = next;
      return next;
    });
  }, [cache]);

  useEffect(() => {
    if (!available) return;
    let current = true;
    const seq = ++requestSeq.current;
    const showActivity = (lastRevisionRef.current !== revision || revision === 0) && !cache?.current;
    lastRevisionRef.current = revision;
    const endActivity = showActivity ? beginActivity(activityRef.current) : () => {};
    void invoke<ClipboardOptionsData>('clipboard_options_get')
      .then((value) => {
        if (!current || seq !== requestSeq.current) return;
        if (!value) {
          setOptions(value);
          return;
        }
        const merged: ClipboardOptionsData = { ...value };
        const patch = latestControlsRef.current;
        if (patch) {
          for (const [key, fieldValue] of Object.entries(patch)) {
            if (fieldValue !== undefined && merged[key as keyof ClipboardOptionsData] === undefined) {
              (merged as Record<string, unknown>)[key] = fieldValue;
            }
          }
        }
        setOptions(merged);
      }, () => {
        if (current && seq === requestSeq.current) setLoadError(true);
      })
      .finally(endActivity);
    return () => { current = false; endActivity(); };
  }, [available, revision, silentRevision, cache, setOptions]);

  useEffect(() => {
    if (!available) return;
    let disposed = false;
    let remove: (() => void) | undefined;
    void listen<ClipboardControls>('clipboard_controls_changed', ({ payload }) => {
      if (disposed || !payload) return;
      const patch = controlsOptionsPatch(payload);
      latestControlsRef.current = patch;
      setOptions((previous) => (previous ? { ...previous, ...patch } : previous));
      silentReload((value) => value + 1);
    }).then((unlisten) => {
      if (disposed) unlisten();
      else remove = unlisten;
    }).catch(() => {});
    return () => {
      disposed = true;
      remove?.();
    };
  }, [available, setOptions]);

  return {
    options,
    setOptions,
    loadError,
    refresh: () => { silentReload((value) => value + 1); },
    retry: () => { setLoadError(false); reload((value) => value + 1); },
  };
}

export type OptionsState = ReturnType<typeof useClipboardOptions>;

function isRuleFormatError(error: unknown): boolean {
  const code = errorCode(error);
  return code === 'clipboard_invalid_pasteboard_type'
    || code === 'clipboard_invalid_regex';
}

export function ClipboardIgnoreRules({ t, state, available, storageUnavailable = false }: {
  t: Translate;
  state: OptionsState;
  available: boolean;
  storageUnavailable?: boolean;
}) {
  const toast = useSettingsToast();
  const [busy, setBusy] = useState(false);
  const [savingSecrets, setSavingSecrets] = useState(false);
  const pending = useRef(false);
  const add = useRef<HTMLButtonElement>(null);
  const apps = state.options?.excludedApps;
  const ignoredTypes = state.options?.ignoredPasteboardTypes ?? [];
  const ignoredRegexps = state.options?.ignoredRegexps ?? [];
  const isDefaultIgnoredTypes = ignoredTypes.length === DEFAULT_IGNORED_PASTEBOARD_TYPES.length
    && DEFAULT_IGNORED_PASTEBOARD_TYPES.every((item) => ignoredTypes.includes(item));
  const ignoreSecrets = Boolean(state.options?.ignoreSecrets);
  const [typeOpen, setTypeOpen] = useState(false);
  const [typeDraft, setTypeDraft] = useState('');
  const [typeInvalid, setTypeInvalid] = useState(false);
  const [regexOpen, setRegexOpen] = useState(false);
  const [regexDraft, setRegexDraft] = useState('');
  const [regexInvalid, setRegexInvalid] = useState(false);

  async function change(bundleId?: string, trigger?: HTMLButtonElement) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    try {
      const next = bundleId
        ? await invoke<ExcludedApp[]>('clipboard_excluded_app_remove', { bundleId })
        : await invoke<ExcludedApp[] | null>('clipboard_excluded_app_pick');
      if (next) {
        if (trigger && trigger === document.activeElement) add.current?.focus({ preventScroll: true });
        state.setOptions((previous) => previous && { ...previous, excludedApps: next });
      }
    } catch (err) {
      if (errorCode(err) === 'clipboard_exclusions_full') toast.error(t('clipboardExclusionsFull'));
      else toast.error(t('clipboardManageAppsFailed'));
    }
    finally {
      pending.current = false;
      setBusy(false);
    }
  }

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

  async function toggleIgnoreSecrets(enabled: boolean) {
    if (pending.current || !state.options) return;
    pending.current = true;
    setSavingSecrets(true);
    try {
      const next = await invoke<boolean>('clipboard_ignore_secrets_set', { enabled });
      state.setOptions((previous) => previous && { ...previous, ignoreSecrets: next });
    } catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { pending.current = false; setSavingSecrets(false); }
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

  return <section aria-labelledby="clipboard-ignore-rules-heading">
    <div className="settings-section-heading clipboard-section-heading">
      <h2 id="clipboard-ignore-rules-heading">{t('clipboardIgnoreRulesHeading')}</h2>
      {!available && <span className="settings-badge">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</span>}
    </div>
    {available && <div className="settings-group clipboard-ignore-group">
      <div className="clipboard-ignore-block">
        <div className="settings-search-row" data-setting-key="clipboard.ignoreSecrets">
          <SettingsField
            htmlFor={state.options ? 'clipboard-ignore-secrets' : undefined}
            label={t('clipboardIgnoreSecrets')}
            subtitle={t('clipboardIgnoreSecretsNote')}
            subtitleId={state.options ? 'clipboard-ignore-secrets-subtitle' : undefined}
          >
            {state.options ? (
              <input
                className="settings-checkbox"
                id="clipboard-ignore-secrets"
                type="checkbox"
                aria-describedby="clipboard-ignore-secrets-subtitle"
                checked={ignoreSecrets}
                aria-disabled={(savingSecrets || busy) || undefined}
                onChange={(event) => { if (!pending.current) void toggleIgnoreSecrets(event.target.checked); }}
              />
            ) : <span className="settings-badge">—</span>}
          </SettingsField>
        </div>
      </div>

      <div className="clipboard-ignore-block settings-search-row" data-setting-key="clipboard.excludedApps">
        <SettingsField
          label={t('clipboardExcludedAppsHeading')}
          labelId="clipboard-excluded-heading"
          className="clipboard-ignore-row"
        >
          <button
            type="button"
            ref={add}
            className="settings-action clipboard-ignore-add"
            disabled={!apps}
            aria-disabled={busy || undefined}
            title={t('clipboardAddApp')}
            aria-label={t('clipboardAddApp')}
            onClick={() => void change()}
          >
            {t('clipboardAddRule')}
          </button>
        </SettingsField>
        {!!apps?.length && <ul className="clipboard-ignore-chips clipboard-excluded-list" role="list" aria-labelledby="clipboard-excluded-heading">
          {apps.map(({ bundleId, name, iconDataUrl }) => {
            const duplicate = apps.some((app) => app.bundleId !== bundleId && app.name === name);
            const identity = duplicate ? `${name} (${bundleId})` : name;
            const remove = t('clipboardRemoveApp').replace('{app}', identity);
            return <li className="clipboard-ignore-chip" key={bundleId}>
              <ExcludedAppIcon url={iconDataUrl} />
              <span className="clipboard-excluded-label" title={bundleId}>{name}</span>
              {duplicate && <span className="clipboard-excluded-bundle" title={bundleId}>{bundleId}</span>}
              <button
                type="button"
                aria-disabled={busy || undefined}
                className="settings-action clipboard-icon-button clipboard-chip-remove"
                title={remove}
                aria-label={remove}
                onClick={(event) => void change(bundleId, event.currentTarget)}
              >
                <X aria-hidden="true" />
              </button>
            </li>;
          })}
        </ul>}
      </div>

      <IgnoreRuleBlock
        settingKey="clipboard.ignoredTypes"
        headingId="clipboard-ignored-types-heading"
        heading={t('clipboardIgnoredTypesHeading')}
        note={t('clipboardIgnoredTypesNote')}
        addLabel={t('clipboardAddType')}
        addText={t('clipboardAddRule')}
        cancelText={t('clipboardCancel')}
        resetLabel={t('clipboardResetTypes')}
        resetText={t('settingsResetSection')}
        resetDisabled={isDefaultIgnoredTypes}
        submitLabel={t('clipboardAddRule')}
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
      />

      <IgnoreRuleBlock
        settingKey="clipboard.ignoredRegex"
        headingId="clipboard-ignored-regex-heading"
        heading={t('clipboardIgnoredRegexHeading')}
        note={t('clipboardIgnoredRegexNote')}
        addLabel={t('clipboardAddRegex')}
        addText={t('clipboardAddRule')}
        cancelText={t('clipboardCancel')}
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
      />
    </div>}
  </section>;
}

function IgnoreRuleBlock({
  settingKey, headingId, heading, note, addLabel, addText, cancelText, resetLabel, resetText, resetDisabled, submitLabel, placeholder, items, removeLabel, editLabel,
  open, onOpenChange, draft, onDraftChange, invalid, onClearInvalid, ready, busy, onSubmit, onEdit, onRemove, onReset,
}: {
  settingKey?: string; headingId: string; heading: string; note?: string; addLabel: string; addText: string; cancelText: string; resetLabel?: string; resetText?: string; resetDisabled?: boolean; submitLabel: string; placeholder: string;
  items: string[]; removeLabel: (value: string) => string; editLabel?: (value: string) => string; open: boolean; onOpenChange: (open: boolean) => void;
  draft: string; onDraftChange: (value: string) => void; invalid: boolean; onClearInvalid?: () => void; ready: boolean; busy: boolean;
  onSubmit: () => Promise<boolean>; onEdit?: (oldValue: string, nextValue: string) => Promise<boolean>; onRemove: (value: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) => Promise<void>; onReset?: () => Promise<void>;
}) {
  const addButton = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const editInputRef = useRef<HTMLInputElement>(null);
  const chipListRef = useRef<HTMLUListElement>(null);
  const restoreEditFocus = useRef<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState('');

  function cancelEdit() {
    onClearInvalid?.();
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
      const buttons = chipListRef.current?.querySelectorAll<HTMLButtonElement>('.clipboard-rule-edit-trigger');
      const match = buttons ? Array.from(buttons).find((btn) => btn.dataset.ruleValue === targetValue) : null;
      (match ?? addButton.current)?.focus({ preventScroll: true });
    }
  }, [editing]);
  useEffect(() => {
    if (editing !== null && !items.includes(editing)) { setEditing(null); setEditDraft(''); }
  }, [items, editing]);

  function close(restoreFocus = false) {
    onOpenChange(false);
    if (restoreFocus) addButton.current?.focus({ preventScroll: true });
  }

  const inFlightEdit = useRef<Promise<boolean> | null>(null);

  async function saveEdit(restoreFocus = true): Promise<boolean> {
    const target = editing;
    if (target === null || !onEdit) return false;
    const shouldRestoreFocus = restoreFocus && document.activeElement === editInputRef.current;
    const trimmed = editDraft.trim();
    if (trimmed === target) {
      onClearInvalid?.();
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

  const editFlushRef = useRef<() => 'ok' | Promise<'ok'>>(() => 'ok');
  editFlushRef.current = () => {
    if (inFlightEdit.current) return inFlightEdit.current.then(() => 'ok');
    if (editing !== null && editDraft.trim() && editDraft.trim() !== editing) {
      return saveEdit(false).then(() => 'ok');
    }
    if (open && draft.trim()) {
      return onSubmit().then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => editFlushRef.current()), []);

  function handleEditChange(nextValue: string) {
    setEditDraft(nextValue);
    onClearInvalid?.();
  }

  const toggleComposerButton = <button
    type="button"
    ref={addButton}
    className="settings-action clipboard-ignore-add"
    title={open ? cancelText : addLabel}
    aria-label={open ? cancelText : addLabel}
    aria-description={note}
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
    {open ? cancelText : addText}
  </button>;

  return <div className="clipboard-ignore-block settings-search-row" data-setting-key={settingKey}>
    <div className="settings-field clipboard-ignore-row">
      <div className="settings-field-main">
        <span id={headingId} className="settings-field-content">{heading}</span>
        {note && <p className="settings-field-subtitle">{note}</p>}
      </div>
      {onReset ? <div className="settings-field-actions">
        <button type="button" className="settings-action settings-section-reset"
          title={resetLabel} aria-label={resetLabel}
          disabled={!ready || resetDisabled} aria-disabled={busy || undefined}
          onMouseDown={(event) => { event.preventDefault(); }}
          onClick={() => {
            if (busy) return;
            cancelEdit();
            void onReset();
          }}>{resetText}</button>
        {toggleComposerButton}
      </div> : toggleComposerButton}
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
                aria-label={editLabel ? editLabel(value) : heading} aria-invalid={invalid || undefined}
                onChange={(event) => handleEditChange(event.target.value)}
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
                void saveEdit(false).then(() => {
                  onOpenChange(false); onClearInvalid?.(); setEditing(value); setEditDraft(value);
                });
                return;
              }
              onOpenChange(false); onClearInvalid?.(); setEditing(value); setEditDraft(value);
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
                void saveEdit(false).then(() => {
                  cancelEdit();
                  void onRemove(value, trigger, addButton.current);
                });
                return;
              }
              if (editing !== null) cancelEdit();
              else onClearInvalid?.();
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
        if (busy || draft.trim() || invalid) return;
        const next = event.relatedTarget as Node | null;
        if (!event.currentTarget.contains(next) && next !== addButton.current) close();
      }}>
      <input ref={inputRef} type="text" className="settings-text-input clipboard-rule-input" value={draft}
        disabled={!ready} readOnly={busy} spellCheck={false} autoComplete="off"
        aria-label={heading} aria-description={note} aria-invalid={invalid || undefined}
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
  </div>;
}

function ExcludedAppIcon({ url }: { url?: string }) {
  const [failed, setFailed] = useState<string>();
  return url && url !== failed
    ? <img className="clipboard-excluded-icon" src={url} alt="" onError={() => setFailed(url)} />
    : <AppWindow className="clipboard-excluded-icon clipboard-icon-fallback" aria-hidden="true" />;
}

function CaptureSizeLimitRow({
  settingKey,
  id,
  label,
  help,
  unit,
  saved,
  min,
  max,
  available,
  ready,
  onSave,
  onError,
  onInvalidSubmit,
}: {
  settingKey: string;
  id: string;
  label: string;
  help: string;
  unit: string;
  saved: number;
  min: number;
  max: number;
  available: boolean;
  ready: boolean;
  onSave: (value: number) => Promise<void>;
  onError: (failed: boolean) => void;
  onInvalidSubmit: () => void;
}) {
  const { inputProps } = useAutoSaveNumberSetting({
    saved,
    min,
    max,
    enabled: available && ready,
    onSave,
    onError,
    onInvalidSubmit,
  });

  return <div className="settings-search-row" data-setting-key={settingKey}>
    <SettingsField htmlFor={available && ready ? id : undefined} label={label} subtitle={help}>
      {available && ready ? <div className="settings-history-limit">
        <input id={id} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={3} className="settings-text-input"
          aria-description={help}
          {...inputProps} />
        <span className="settings-input-unit">{unit}</span>
      </div> : <span className="settings-badge">—</span>}
    </SettingsField>
  </div>;
}

export function ClipboardCaptureSizeLimits({ t, state, available }: {
  t: Translate;
  state: OptionsState;
  available: boolean;
}) {
  const toast = useSettingsToast();
  const options = state.options;
  const maxTextSizeMb = options?.maxTextSizeMb ?? DEFAULT_MAX_TEXT_CAPTURE_MB;
  const maxImageSizeMb = options?.maxImageSizeMb ?? DEFAULT_MAX_IMAGE_CAPTURE_MB;

  function handleSaveError(failed: boolean) {
    if (failed) toast.error(t('clipboardSettingsSaveFailed'));
  }

  async function saveTextLimit(value: number) {
    await invoke('clipboard_capture_limits_set', { maxTextSizeMb: value });
    state.setOptions((previous) => previous && { ...previous, maxTextSizeMb: value });
  }

  async function saveImageLimit(value: number) {
    await invoke('clipboard_capture_limits_set', { maxImageSizeMb: value });
    state.setOptions((previous) => previous && { ...previous, maxImageSizeMb: value });
  }

  return <>
    <CaptureSizeLimitRow
      settingKey="clipboard.maxTextSize"
      id="clipboard-max-text-size"
      label={t('clipboardMaxTextSize')}
      help={t('clipboardMaxTextSizeHelp')}
      unit={t('storageUnitMb')}
      saved={maxTextSizeMb}
      min={MIN_TEXT_CAPTURE_MB}
      max={MAX_TEXT_CAPTURE_MB}
      available={available}
      ready={Boolean(options)}
      onSave={saveTextLimit}
      onError={handleSaveError}
      onInvalidSubmit={() => toast.error(formatOutOfRange(t, MIN_TEXT_CAPTURE_MB, MAX_TEXT_CAPTURE_MB))}
    />
    <CaptureSizeLimitRow
      settingKey="clipboard.maxImageSize"
      id="clipboard-max-image-size"
      label={t('clipboardMaxImageSize')}
      help={t('clipboardMaxImageSizeHelp')}
      unit={t('storageUnitMb')}
      saved={maxImageSizeMb}
      min={MIN_IMAGE_CAPTURE_MB}
      max={MAX_IMAGE_CAPTURE_MB}
      available={available}
      ready={Boolean(options)}
      onSave={saveImageLimit}
      onError={handleSaveError}
      onInvalidSubmit={() => toast.error(formatOutOfRange(t, MIN_IMAGE_CAPTURE_MB, MAX_IMAGE_CAPTURE_MB))}
    />
  </>;
}

function ImageHeightField({ t, savedHeight, available, resetToken, onNonDefaultChange }: {
  t: Translate;
  savedHeight: number;
  available: boolean;
  resetToken?: number;
  onNonDefaultChange?: (nonDefault: boolean) => void;
}) {
  const toast = useSettingsToast();
  const [localSaved, setLocalSaved] = useState(savedHeight);
  useEffect(() => { setLocalSaved(savedHeight); }, [savedHeight]);

  const { dirty, inputProps } = useAutoSaveNumberSetting({
    saved: localSaved,
    min: MIN_CLIPBOARD_IMAGE_HEIGHT,
    max: MAX_CLIPBOARD_IMAGE_HEIGHT,
    enabled: available,
    resetToken,
    onSave: async (value) => {
      await invoke('records_image_height_set', { height: value });
      setLocalSaved(value);
    },
    onError: (failed) => {
      if (failed) toast.error(t('clipboardSettingsSaveFailed'));
    },
    onInvalidSubmit: () => {
      toast.error(formatOutOfRange(t, MIN_CLIPBOARD_IMAGE_HEIGHT, MAX_CLIPBOARD_IMAGE_HEIGHT));
    },
  });

  const nonDefault = dirty || localSaved !== DEFAULT_CLIPBOARD_IMAGE_HEIGHT;
  useEffect(() => {
    onNonDefaultChange?.(nonDefault);
  }, [nonDefault, onNonDefaultChange]);

  return <div className="settings-search-row" data-setting-key="clipboard.imageHeight">
    <SettingsField htmlFor={available ? 'clipboard-image-height' : undefined} label={t('clipboardImageHeight')} subtitle={t('clipboardImageHeightHelp')}>
      {available ? <div className="settings-history-limit">
        <input id="clipboard-image-height" type="text" inputMode="numeric" pattern="[0-9]+" maxLength={4} className="settings-text-input"
          aria-description={t('clipboardImageHeightHelp')}
          {...inputProps} />
        <span className="settings-input-unit">px</span>
      </div> : <span className="settings-badge">—</span>}
    </SettingsField>
  </div>;
}

export function ClipboardReuseSettings({
  t,
  state,
  available,
  platformAvailable,
  storageUnavailable = false,
  locale,
  windowPositionMode = 'mouse',
  recordsOpenFocus,
  imageHeight,
  search,
  initialHoverPreviewEnabled,
  command,
  shortcutSlot,
  needsAccessibilityPermission = false,
  native = true,
}: {
  t: Translate;
  state: OptionsState;
  available?: boolean;
  platformAvailable: boolean;
  storageUnavailable?: boolean;
  locale: string;
  windowPositionMode?: WindowPositionMode;
  recordsOpenFocus: RecordsOpenFocus;
  imageHeight: number;
  search: ClipboardSearchOptions;
  initialHoverPreviewEnabled?: boolean;
  command: ViewProps['command'];
  shortcutSlot?: ReactNode;
  needsAccessibilityPermission?: boolean;
  native?: boolean;
}) {
  const toast = useSettingsToast();
  const [openMenu, setOpenMenu] = useState<'windowPosition' | 'focus' | 'pasteFormat' | 'leftClick' | 'middleClick' | 'deleteConfirm' | null>(null);
  const [savingField, setSavingField] = useState<'pasteFormat' | 'leftClick' | 'middleClick' | 'autoPreview' | 'promoteOnPaste' | 'deleteConfirm' | 'keepSearchOnHide' | 'keepFilterOnHide' | 'showInvisibleCharacters' | null>(null);
  const [displayPreviewResetToken, setDisplayPreviewResetToken] = useState(0);
  const [imageHeightNonDefault, setImageHeightNonDefault] = useState(imageHeight !== DEFAULT_CLIPBOARD_IMAGE_HEIGHT);
  const behaviorPending = useRef(false);
  const id = useId();
  const options = state.options;
  const canConfigurePreview = available ?? platformAvailable;
  const leftClickAction = normalizeClipboardLeftClickAction(options?.leftClickAction);
  const middleClickAction = normalizeClipboardMiddleClickAction(options?.middleClickAction);
  const deleteConfirmPolicy = normalizeDeleteConfirmPolicy(options?.deleteConfirmPolicy);
  const promoteOnPaste = options?.promoteOnPaste !== false;
  const keepSearchOnHide = options?.keepSearchOnHide !== false;
  const keepFilterOnHide = options?.keepFilterOnHide !== false;
  const showInvisibleCharacters = Boolean(options?.showInvisibleCharacters);
  const hoverPreviewEnabled = (options?.hoverPreviewEnabled ?? initialHoverPreviewEnabled) !== false;
  const savedDelay = options?.hoverPreviewDelayMs ?? DEFAULT_HOVER_PREVIEW_DELAY_MS;

  useEffect(() => {
    setOpenMenu(null);
  }, [locale]);

  const {
    dirty: delayDirty,
    inputProps: delayInputProps,
  } = useAutoSaveNumberSetting({
    saved: savedDelay,
    min: 0,
    max: MAX_HOVER_PREVIEW_DELAY_MS,
    enabled: canConfigurePreview && Boolean(options),
    resetToken: displayPreviewResetToken,
    onSave: async (value) => {
      await invoke('clipboard_behavior_set', { hoverPreviewDelayMs: value });
      state.setOptions((previous) => previous && { ...previous, hoverPreviewDelayMs: value });
    },
    onError: (failed) => {
      if (failed) toast.error(t('clipboardSettingsSaveFailed'));
    },
    onInvalidSubmit: () => {
      toast.error(formatOutOfRange(t, 0, MAX_HOVER_PREVIEW_DELAY_MS));
    },
  });

  const isDefaultPasteActions = Boolean(options)
    && (!platformAvailable || !options?.pasteAsPlainText)
    && leftClickAction === DEFAULT_LEFT_CLICK_ACTION
    && middleClickAction === DEFAULT_MIDDLE_CLICK_ACTION
    && promoteOnPaste
    && deleteConfirmPolicy === DEFAULT_DELETE_CONFIRM_POLICY;

  const isDefaultDisplayPreview = Boolean(options)
    && !imageHeightNonDefault
    && !showInvisibleCharacters
    && hoverPreviewEnabled
    && savedDelay === DEFAULT_HOVER_PREVIEW_DELAY_MS
    && !delayDirty
    && (options?.linkPreviewEnabled !== false);

  const isDefaultWindowSearch = Boolean(options)
    && windowPositionMode === 'mouse'
    && recordsOpenFocus === 'search'
    && search.mode === defaultClipboardSearch.mode
    && keepSearchOnHide
    && keepFilterOnHide;

  async function changeBehavior(
    field: 'pasteFormat' | 'leftClick' | 'middleClick' | 'autoPreview' | 'promoteOnPaste' | 'deleteConfirm' | 'keepSearchOnHide' | 'keepFilterOnHide' | 'showInvisibleCharacters',
    next: ClipboardBehaviorSetParams,
  ) {
    if (!options || behaviorPending.current) return;
    if ('pasteAsPlainText' in next && next.pasteAsPlainText === options.pasteAsPlainText) return;
    if ('leftClickAction' in next && next.leftClickAction === leftClickAction) return;
    if ('middleClickAction' in next && next.middleClickAction === middleClickAction) return;
    if ('hoverPreviewEnabled' in next && next.hoverPreviewEnabled === hoverPreviewEnabled) return;
    if ('promoteOnPaste' in next && next.promoteOnPaste === promoteOnPaste) return;
    if ('deleteConfirmPolicy' in next && next.deleteConfirmPolicy === deleteConfirmPolicy) return;
    if ('keepSearchOnHide' in next && next.keepSearchOnHide === keepSearchOnHide) return;
    if ('keepFilterOnHide' in next && next.keepFilterOnHide === keepFilterOnHide) return;
    if ('showInvisibleCharacters' in next && next.showInvisibleCharacters === showInvisibleCharacters) return;
    behaviorPending.current = true;
    setSavingField(field);
    try {
      await invoke('clipboard_behavior_set', next);
      state.setOptions((previous) => previous && { ...previous, ...next });
    } catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { behaviorPending.current = false; setSavingField(null); }
  }

  const pasteFormats = [{ code: 'original', name: t('clipboardPasteOriginal') }, { code: 'plain', name: t('clipboardPastePlain') }];
  const leftClickActionItems: { code: ClipboardLeftClickAction; name: string }[] = [
    { code: 'clickPaste', name: t('clipboardLeftClickPaste') },
    { code: 'doubleClickPaste', name: t('clipboardLeftDoubleClickPaste') },
    { code: 'clickCopy', name: t('clipboardLeftClickCopy') },
    { code: 'doubleClickCopy', name: t('clipboardLeftDoubleClickCopy') },
    { code: 'none', name: t('clipboardMouseActionNone') },
  ];
  const middleClickActionItems: { code: ClipboardMiddleClickAction; name: string }[] = [
    { code: 'none', name: t('clipboardMouseActionNone') },
    { code: 'paste', name: t('clipboardMouseActionPaste') },
    { code: 'copy', name: t('clipboardMouseActionCopy') },
    { code: 'toggleDetail', name: t('clipboardMouseActionToggleDetail') },
  ];
  const deleteConfirmPolicyItems: { code: DeleteConfirmPolicy; name: string }[] = [
    { code: 'marked', name: t('clipboardDeleteConfirmMarked') },
    { code: 'always', name: t('clipboardDeleteConfirmAlways') },
    { code: 'never', name: t('clipboardDeleteConfirmNever') },
  ];
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');
  const unavailable = <span className="settings-badge">{platformAvailable ? '—' : unavailableLabel}</span>;
  const previewUnavailable = <span className="settings-badge">{canConfigurePreview ? '—' : unavailableLabel}</span>;
  const toggleBehaviorMenu = (menu: 'pasteFormat' | 'leftClick' | 'middleClick' | 'deleteConfirm') => (next: boolean) => {
    if (!next || !behaviorPending.current) setOpenMenu(next ? menu : null);
  };
  const renderBehaviorCheckbox = (
    settingKey: string,
    slug: string,
    label: string,
    field: 'autoPreview' | 'promoteOnPaste' | 'keepSearchOnHide' | 'keepFilterOnHide' | 'showInvisibleCharacters',
    checked: boolean,
    buildNext: (checked: boolean) => ClipboardBehaviorSetParams,
    fieldAvailable = canConfigurePreview,
    subtitle?: string,
  ) => {
    const subtitleId = subtitle && fieldAvailable && options ? `${id}-${slug}-subtitle` : undefined;
    return <div className="settings-search-row" data-setting-key={settingKey}>
      <SettingsField
        htmlFor={fieldAvailable && options ? `${id}-${slug}` : undefined}
        label={label}
        subtitle={subtitle}
        subtitleId={subtitleId}
      >
        {fieldAvailable && options
          ? <input
              id={`${id}-${slug}`}
              type="checkbox"
              className="settings-checkbox clipboard-behavior-checkbox"
              aria-describedby={subtitleId}
              checked={checked}
              aria-disabled={savingField === field || undefined}
              onChange={(event) => { if (!behaviorPending.current) void changeBehavior(field, buildNext(event.target.checked)); }}
            />
          : <span className="settings-badge">{fieldAvailable ? '—' : unavailableLabel}</span>}
      </SettingsField>
    </div>;
  };

  const needsMousePasteAccessibility = needsAccessibilityPermission
    && (leftClickAction === 'clickPaste' || leftClickAction === 'doubleClickPaste' || middleClickAction === 'paste');
  const needsCursorAccessibility = needsAccessibilityPermission && windowPositionMode === 'cursor';

  return <>
    <section aria-labelledby="clipboard-window-search-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-window-search-heading">{t('clipboardWindowSearch')}</h2>
        <SectionResetAction
          t={t}
          section="clipboardWindowSearch"
          disabled={!canConfigurePreview || !options || isDefaultWindowSearch}
          onAfterReset={() => {
            setOpenMenu(null);
            state.refresh?.();
          }}
          onError={() => toast.error(t('settingsResetFailed'))}
        />
      </div>
      <div className="settings-group">
        {shortcutSlot}
        <div className="settings-search-row" data-setting-key="clipboard.windowPosition">
          <SettingsField htmlFor={storageUnavailable ? undefined : 'clipboard-window-position-mode'} label={t('windowPosition')}>
            {storageUnavailable ? <span className="settings-badge">{t('storageUnavailable')}</span> :
              <SearchableDropdown
                id="clipboard-window-position-mode"
                value={windowPositionMode}
                onChange={(mode) => void command('window_position_mode_set', { mode: mode as WindowPositionMode })}
                label={t('windowPosition')}
                items={windowPositionItems(t)}
                open={openMenu === 'windowPosition'}
                onOpenChange={(next) => setOpenMenu(next ? 'windowPosition' : null)}
                t={t}
                side="bottom"
                searchable={false}
                settings
              />}
          </SettingsField>
        </div>
        {needsCursorAccessibility && <SettingsWarningBanner
          title={t('accessibility')}
          message={t('windowPositionCursorPermissionNote')}
          action={<button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request', { permission: 'accessibility' })}>
            {t('requestPermission')}
          </button>}
        />}

        <div className="settings-search-row" data-setting-key="clipboard.openFocus">
          <SettingsField htmlFor={storageUnavailable ? undefined : 'records-open-focus'} label={t('recordsOpenFocus')}>
            {storageUnavailable ? <span className="settings-badge">{t('storageUnavailable')}</span> :
              <SearchableDropdown
                id="records-open-focus"
                value={recordsOpenFocus}
                onChange={(focus) => void command('records_open_focus_set', { focus: focus as RecordsOpenFocus })}
                label={t('recordsOpenFocus')}
                items={[{ code: 'search', name: t('recordsFocusSearch') }, { code: 'list', name: t('recordsFocusList') }]}
                open={openMenu === 'focus'}
                onOpenChange={(next) => setOpenMenu(next ? 'focus' : null)}
                t={t}
                side="bottom"
                searchable={false}
                settings
              />}
          </SettingsField>
        </div>

        <div className="settings-search-row" data-setting-key="clipboard.searchRule">
          <ClipboardSearchRuleRow t={t} search={search} available={canConfigurePreview} storageUnavailable={storageUnavailable} locale={locale} />
        </div>

        {renderBehaviorCheckbox('clipboard.keepSearchOnHide', 'keep-search-on-hide', t('clipboardKeepSearchOnHide'), 'keepSearchOnHide', keepSearchOnHide, (checked) => ({ keepSearchOnHide: checked }))}
        {renderBehaviorCheckbox('clipboard.keepFilterOnHide', 'keep-filter-on-hide', t('clipboardKeepFilterOnHide'), 'keepFilterOnHide', keepFilterOnHide, (checked) => ({ keepFilterOnHide: checked }))}
      </div>
    </section>

    <section aria-labelledby="clipboard-paste-actions-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-paste-actions-heading">{t('clipboardPasteActions')}</h2>
        <SectionResetAction
          t={t}
          section="clipboardPasteActions"
          disabled={!canConfigurePreview || !options || isDefaultPasteActions}
          onAfterReset={() => {
            setOpenMenu(null);
            state.refresh?.();
          }}
          onError={() => toast.error(t('settingsResetFailed'))}
        />
      </div>
      <div className="settings-card-stack">
        <div className="settings-group">
          <div className="settings-search-row" data-setting-key="clipboard.pasteFormat">
            <SettingsField htmlFor={platformAvailable && options ? `${id}-paste-format` : undefined} label={t('clipboardPasteFormat')} className="clipboard-option-row">
              {platformAvailable && options ? <div className="clipboard-picker" data-pending={savingField === 'pasteFormat' || undefined}>
                <SearchableDropdown
                  id={`${id}-paste-format`}
                  value={options.pasteAsPlainText ? 'plain' : 'original'}
                  label={t('clipboardPasteFormat')}
                  items={pasteFormats}
                  t={t}
                  settings
                  searchable={false}
                  side="bottom"
                  menuWidth={218}
                  open={openMenu === 'pasteFormat'}
                  onOpenChange={toggleBehaviorMenu('pasteFormat')}
                  onChange={(value) => void changeBehavior('pasteFormat', { pasteAsPlainText: value === 'plain' })}
                />
              </div> : unavailable}
            </SettingsField>
          </div>

          {renderBehaviorCheckbox('clipboard.promoteOnPaste', 'promote-on-paste', t('clipboardPromoteOnPaste'), 'promoteOnPaste', promoteOnPaste, (checked) => ({ promoteOnPaste: checked }), canConfigurePreview, t('clipboardPromoteOnPasteSubtitle'))}

          <div className="settings-search-row" data-setting-key="clipboard.deleteConfirmPolicy">
            <SettingsField htmlFor={canConfigurePreview && options ? `${id}-delete-confirm` : undefined} label={t('clipboardDeleteConfirmPolicy')} className="clipboard-option-row">
              {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'deleteConfirm' || undefined}>
                <SearchableDropdown
                  id={`${id}-delete-confirm`}
                  value={deleteConfirmPolicy}
                  label={t('clipboardDeleteConfirmPolicy')}
                  items={deleteConfirmPolicyItems}
                  t={t}
                  settings
                  searchable={false}
                  side="bottom"
                  menuWidth={228}
                  open={openMenu === 'deleteConfirm'}
                  onOpenChange={toggleBehaviorMenu('deleteConfirm')}
                  onChange={(value) => void changeBehavior('deleteConfirm', { deleteConfirmPolicy: value as DeleteConfirmPolicy })}
                />
              </div> : previewUnavailable}
            </SettingsField>
          </div>
        </div>

        <div className="settings-group">
          <div className="settings-search-row" data-setting-key="clipboard.leftClickAction">
            <SettingsField htmlFor={canConfigurePreview && options ? `${id}-left-click` : undefined} label={t('clipboardLeftClickAction')} className="clipboard-option-row">
              {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'leftClick' || undefined}>
                <SearchableDropdown
                  id={`${id}-left-click`}
                  value={leftClickAction}
                  label={t('clipboardLeftClickAction')}
                  items={leftClickActionItems}
                  t={t}
                  settings
                  searchable={false}
                  side="bottom"
                  menuWidth={218}
                  open={openMenu === 'leftClick'}
                  onOpenChange={toggleBehaviorMenu('leftClick')}
                  onChange={(value) => void changeBehavior('leftClick', { leftClickAction: value as ClipboardLeftClickAction })}
                />
              </div> : previewUnavailable}
            </SettingsField>
          </div>

          <div className="settings-search-row" data-setting-key="clipboard.middleClickAction">
            <SettingsField htmlFor={canConfigurePreview && options ? `${id}-middle-click` : undefined} label={t('clipboardMiddleClickAction')} className="clipboard-option-row">
              {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'middleClick' || undefined}>
                <SearchableDropdown
                  id={`${id}-middle-click`}
                  value={middleClickAction}
                  label={t('clipboardMiddleClickAction')}
                  items={middleClickActionItems}
                  t={t}
                  settings
                  searchable={false}
                  side="bottom"
                  menuWidth={200}
                  open={openMenu === 'middleClick'}
                  onOpenChange={toggleBehaviorMenu('middleClick')}
                  onChange={(value) => void changeBehavior('middleClick', { middleClickAction: value as ClipboardMiddleClickAction })}
                />
              </div> : previewUnavailable}
            </SettingsField>
          </div>
          {needsMousePasteAccessibility && <SettingsWarningBanner
            title={t('accessibility')}
            message={t('clipboardAutoPastePermissionNote')}
            action={<button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request', { permission: 'accessibility' })}>
              {t('requestPermission')}
            </button>}
          />}
        </div>
      </div>
    </section>

    <section aria-labelledby="clipboard-display-preview-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-display-preview-heading">{t('clipboardDisplayPreview')}</h2>
        <SectionResetAction
          t={t}
          section="clipboardDisplayPreview"
          disabled={!canConfigurePreview || !options || isDefaultDisplayPreview}
          onAfterReset={() => {
            setOpenMenu(null);
            setDisplayPreviewResetToken((value) => value + 1);
            state.refresh?.();
          }}
          onError={() => toast.error(t('settingsResetFailed'))}
        />
      </div>
      <div className="settings-group">
        <ImageHeightField t={t} savedHeight={imageHeight} available={canConfigurePreview} resetToken={displayPreviewResetToken} onNonDefaultChange={setImageHeightNonDefault} />
        {renderBehaviorCheckbox('clipboard.autoPreview', 'auto-preview', t('clipboardAutoPreview'), 'autoPreview', hoverPreviewEnabled, (checked) => ({ hoverPreviewEnabled: checked }), canConfigurePreview, t('clipboardAutoPreviewSubtitle'))}
        <div className="settings-search-row" data-setting-key="clipboard.previewDelay">
          <SettingsField
            htmlFor={canConfigurePreview && options ? `${id}-preview-delay` : undefined}
            label={t('clipboardPreviewDelay')}
            subtitle={t('clipboardPreviewDelayHelp')}
            dimmed={!hoverPreviewEnabled}
          >
            {canConfigurePreview && options ? <div className="settings-history-limit">
              <input
                id={`${id}-preview-delay`}
                type="text"
                inputMode="numeric"
                pattern="[0-9]+"
                maxLength={5}
                className="settings-text-input"
                aria-description={t('clipboardPreviewDelayHelp')}
                {...delayInputProps}
              />
              <span className="settings-input-unit">ms</span>
            </div> : <span className="settings-badge">{canConfigurePreview ? '—' : unavailableLabel}</span>}
          </SettingsField>
        </div>
        {renderBehaviorCheckbox(
          'clipboard.showInvisibleCharacters',
          'show-invisible-characters',
          t('clipboardShowInvisibleCharacters'),
          'showInvisibleCharacters',
          showInvisibleCharacters,
          (checked) => ({ showInvisibleCharacters: checked }),
          canConfigurePreview,
          t('clipboardShowInvisibleCharactersSubtitle'),
        )}
        <div className="settings-search-row" data-setting-key="clipboard.linkPreviews">
          <ClipboardLinkPreviewRow t={t} state={state} available={canConfigurePreview} storageUnavailable={storageUnavailable} />
        </div>
      </div>
    </section>
  </>;
}

export function ClipboardLinkPreviewRow({ t, state, available, storageUnavailable = false }: {
  t: Translate;
  state: OptionsState;
  available: boolean;
  storageUnavailable?: boolean;
}) {
  const toast = useSettingsToast();
  const id = useId();
  const [saving, setSaving] = useState(false);
  const pending = useRef(false);
  const options = state.options;
  const linkPreviewEnabled = options?.linkPreviewEnabled !== false;
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');

  async function changeLinkPreview(enabled: boolean) {
    if (!options || pending.current) return;
    if (enabled === (options.linkPreviewEnabled !== false)) return;
    pending.current = true;
    setSaving(true);
    try {
      await invoke('clipboard_link_preview_set', { enabled });
      state.setOptions((previous) => previous && { ...previous, linkPreviewEnabled: enabled });
    } catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { pending.current = false; setSaving(false); }
  }

  return <SettingsField
    htmlFor={available && options ? `${id}-link-preview` : undefined}
    label={t('clipboardLinkPreviews')}
    subtitle={t('clipboardLinkPreviewsSubtitle')}
    subtitleId={available && options ? `${id}-link-preview-subtitle` : undefined}
  >
    {available && options
      ? <input
          id={`${id}-link-preview`}
          type="checkbox"
          className="settings-checkbox clipboard-behavior-checkbox"
          aria-describedby={`${id}-link-preview-subtitle`}
          checked={linkPreviewEnabled}
          aria-disabled={saving || undefined}
          onChange={(event) => { if (!pending.current) void changeLinkPreview(event.target.checked); }}
        />
      : <span className="settings-badge">{available ? '—' : unavailableLabel}</span>}
  </SettingsField>;
}
