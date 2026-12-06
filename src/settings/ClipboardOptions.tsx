import { useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { AppWindow, Plus, RotateCcw, X } from 'lucide-react';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import type { ViewProps } from '../App';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import type { ClipboardBehaviorSetParams, SettingsSectionId } from '../shared/contracts';
import { defaultClipboardSearch, type ClipboardSearchOptions } from '../shared/clipboardSearch';
import {
  DEFAULT_CLIPBOARD_IMAGE_HEIGHT,
  DEFAULT_DELETE_CONFIRM_POLICY,
  DEFAULT_HOVER_PREVIEW_DELAY_MS,
  DEFAULT_LEFT_CLICK_ACTION,
  DEFAULT_MAX_IMAGE_CAPTURE_MB,
  DEFAULT_MAX_TEXT_CAPTURE_MB,
  DEFAULT_MIDDLE_CLICK_ACTION,
  DEFAULT_QUICK_PASTE_SLOT_COUNT,
  MAX_CLIPBOARD_IMAGE_HEIGHT,
  MAX_HOVER_PREVIEW_DELAY_MS,
  MAX_IMAGE_CAPTURE_MB,
  MAX_QUICK_PASTE_SLOT_COUNT,
  MAX_TEXT_CAPTURE_MB,
  MIN_CLIPBOARD_IMAGE_HEIGHT,
  MIN_IMAGE_CAPTURE_MB,
  MIN_QUICK_PASTE_SLOT_COUNT,
  MIN_TEXT_CAPTURE_MB,
  normalizeClipboardLeftClickAction,
  normalizeClipboardMiddleClickAction,
  normalizeDeleteConfirmPolicy,
  normalizeQuickPasteSlotCount,
  type ClipboardControls,
  type ClipboardLeftClickAction,
  type ClipboardMiddleClickAction,
  type DeleteConfirmPolicy,
  type RecordsOpenFocus,
} from '../shared/clipboardShortcuts';
import type { MessageKey, Translate } from '../shared/i18n';
import { ClipboardSearchRuleRow } from './ClipboardSearchSettings';
import { SettingHintTip } from './SettingHintTip';
import { SettingsDialog } from './SettingsDialog';
import { SettingsField } from './SettingsField';
import { errorCode } from './ShortcutCapture';
import {
  SETTINGS_AUTO_SAVE_DELAY_MS,
  formatNumberRangeNote,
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
  promoteOnPaste?: boolean;
  deleteConfirmPolicy?: DeleteConfirmPolicy;
  keepSearchOnHide?: boolean;
  keepFilterOnHide?: boolean;
  quickPasteSlotCount?: number;
  soundFeedbackEnabled?: boolean;
  showInvisibleCharacters?: boolean;
  maxTextSizeMb?: number;
  maxImageSizeMb?: number;
};
const UNIVERSAL_CLIPBOARD_TYPE = 'com.apple.is-remote-clipboard';
export const DEFAULT_IGNORED_PASTEBOARD_TYPES = [
  'Pasteboard generator type',
  'com.agilebits.onepassword',
  'com.typeit4me.clipping',
  'de.petermaurer.TransientPasteboardType',
  'net.antelle.keeweb',
] as const;

function controlsOptionsPatch(controls: ClipboardControls): Partial<ClipboardOptionsData> {
  return {
    ...(controls.leftClickAction !== undefined ? { leftClickAction: controls.leftClickAction } : {}),
    ...(controls.middleClickAction !== undefined ? { middleClickAction: controls.middleClickAction } : {}),
    ...(controls.hoverPreviewEnabled !== undefined ? { hoverPreviewEnabled: controls.hoverPreviewEnabled } : {}),
    ...(controls.hoverPreviewDelayMs !== undefined ? { hoverPreviewDelayMs: controls.hoverPreviewDelayMs } : {}),
    ...(controls.linkPreviewEnabled !== undefined ? { linkPreviewEnabled: controls.linkPreviewEnabled } : {}),
    ...(controls.promoteOnPaste !== undefined ? { promoteOnPaste: controls.promoteOnPaste } : {}),
    ...(controls.deleteConfirmPolicy !== undefined ? { deleteConfirmPolicy: controls.deleteConfirmPolicy } : {}),
    ...(controls.keepSearchOnHide !== undefined ? { keepSearchOnHide: controls.keepSearchOnHide } : {}),
    ...(controls.keepFilterOnHide !== undefined ? { keepFilterOnHide: controls.keepFilterOnHide } : {}),
    ...(controls.quickPasteSlotCount !== undefined ? { quickPasteSlotCount: controls.quickPasteSlotCount } : {}),
    ...(controls.soundFeedbackEnabled !== undefined ? { soundFeedbackEnabled: controls.soundFeedbackEnabled } : {}),
    ...(controls.showInvisibleCharacters !== undefined ? { showInvisibleCharacters: controls.showInvisibleCharacters } : {}),
  };
}

export function SectionResetConfirmDialog({
  t,
  title,
  description,
  loading,
  error,
  onCancel,
  onConfirm,
}: {
  t: Translate;
  title: string;
  description: string;
  loading: boolean;
  error?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return <SettingsDialog
    role="alertdialog"
    title={title}
    description={description}
    loading={loading}
    loadingLabel={t('working')}
    onClose={onCancel}
    onConfirm={onConfirm}
  >
    {error && <p className="settings-field-note settings-error" role="alert">{t('settingsResetFailed')}</p>}
    <div className="settings-dialog-actions">
      <button type="button" data-dialog-action="cancel" className="settings-action" aria-keyshortcuts="Escape" disabled={loading} onClick={onCancel}>
        {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
      </button>
      <button type="button" data-initial-focus className="settings-action clipboard-confirm-action" aria-keyshortcuts="Enter" disabled={loading} onClick={onConfirm}>
        {t('settingsResetConfirm')}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
      </button>
    </div>
  </SettingsDialog>;
}

export function SectionResetAction({
  t,
  section,
  sectionTitle,
  disabled = false,
  onAfterReset,
}: {
  t: Translate;
  section: SettingsSectionId;
  sectionTitle: string;
  disabled?: boolean;
  onAfterReset?: () => void | Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [error, setError] = useState(false);
  const pending = useRef(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  function close() {
    if (pending.current) return;
    setOpen(false);
    setError(false);
  }

  async function confirm() {
    if (pending.current) return;
    pending.current = true;
    setResetting(true);
    setError(false);
    try {
      await invoke('settings_section_reset', { section });
      await onAfterReset?.();
      if (mounted.current) setOpen(false);
    } catch {
      if (mounted.current) setError(true);
    } finally {
      pending.current = false;
      if (mounted.current) setResetting(false);
    }
  }

  return <>
    <button
      type="button"
      className="settings-action settings-section-reset"
      aria-haspopup="dialog"
      disabled={disabled}
      aria-disabled={resetting || undefined}
      onClick={(event) => {
        if (pending.current || resetting) return;
        event.currentTarget.focus({ preventScroll: true });
        setError(false);
        setOpen(true);
      }}
    >
      {t('settingsResetSection')}
    </button>
    {open && <SectionResetConfirmDialog
      t={t}
      title={t('settingsResetSectionTitle').replace('{section}', sectionTitle)}
      description={t('settingsResetSectionDescription')}
      loading={resetting}
      error={error}
      onCancel={close}
      onConfirm={() => void confirm()}
    />}
  </>;
}

export function useClipboardOptions(available: boolean, activity?: ActivityTracker) {
  const [options, setOptions] = useState<ClipboardOptionsData>();
  const [loadError, setLoadError] = useState(false);
  const [revision, reload] = useState(0);
  const [silentRevision, silentReload] = useState(0);
  const activityRef = useRef(activity);
  activityRef.current = activity;
  const requestSeq = useRef(0);
  const latestControlsRef = useRef<Partial<ClipboardOptionsData> | null>(null);
  const lastRevisionRef = useRef(revision);

  useEffect(() => {
    if (!available) return;
    let current = true;
    const seq = ++requestSeq.current;
    const showActivity = lastRevisionRef.current !== revision || revision === 0;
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
  }, [available, revision, silentRevision]);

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
  }, [available]);

  return {
    options,
    setOptions,
    loadError,
    refresh: () => { silentReload((value) => value + 1); },
    retry: () => { setLoadError(false); reload((value) => value + 1); },
  };
}

export type OptionsState = ReturnType<typeof useClipboardOptions>;

function ruleErrorMessage(error: unknown): MessageKey {
  const code = errorCode(error);
  if (code === 'clipboard_exclusions_full') return 'clipboardExclusionsFull';
  if (code === 'clipboard_invalid_pasteboard_type') return 'clipboardInvalidType';
  if (code === 'clipboard_invalid_regex') return 'clipboardInvalidRegex';
  return 'clipboardSettingsSaveFailed';
}

export function ClipboardIgnoreRules({ t, state, available, storageUnavailable = false }: {
  t: Translate;
  state: OptionsState;
  available: boolean;
  storageUnavailable?: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [savingPreset, setSavingPreset] = useState<'universal' | 'secrets' | null>(null);
  const pending = useRef(false);
  const [error, setError] = useState(false);
  const add = useRef<HTMLButtonElement>(null);
  const apps = state.options?.excludedApps;
  const ignoredTypes = state.options?.ignoredPasteboardTypes ?? [];
  const ignoredRegexps = state.options?.ignoredRegexps ?? [];
  const ignoreUniversal = ignoredTypes.includes(UNIVERSAL_CLIPBOARD_TYPE);
  const customIgnoredTypes = ignoredTypes.filter((value) => value !== UNIVERSAL_CLIPBOARD_TYPE);
  const isDefaultIgnoredTypes = customIgnoredTypes.length === DEFAULT_IGNORED_PASTEBOARD_TYPES.length
    && DEFAULT_IGNORED_PASTEBOARD_TYPES.every((item) => customIgnoredTypes.includes(item));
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
    } catch (err) { setTypeError(ruleErrorMessage(err)); return false; }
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

  async function resetTypes() {
    if (pending.current || !state.options) return;
    pending.current = true;
    setBusy(true);
    setTypeError(null);
    try {
      const next = await invoke<string[]>('clipboard_ignored_types_reset');
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      setTypeOpen(false);
      setTypeDraft('');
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
      setTypeError(ruleErrorMessage(err));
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
    } catch (err) { setPresetError(ruleErrorMessage(err)); }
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
    } catch (err) { setRegexError(ruleErrorMessage(err)); return false; }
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
        <div className="settings-search-row" data-setting-key="privacy.ignoreSecrets">
          <SettingsField
            label={t('clipboardIgnoreSecrets')}
            subtitle={t('clipboardIgnoreSecretsNote')}
            labelId="clipboard-ignore-secrets-label"
            t={t}
          >
            <input
              className="settings-checkbox"
              id="clipboard-ignore-secrets"
              type="checkbox"
              aria-labelledby="clipboard-ignore-secrets-label"
              aria-description={t('clipboardIgnoreSecretsNote')}
              checked={ignoreSecrets}
              disabled={!state.options}
              aria-disabled={savingPreset === 'secrets' || undefined}
              onChange={(event) => { if (!pending.current) void toggleIgnoreSecrets(event.target.checked); }}
            />
          </SettingsField>
        </div>
        <div className="settings-search-row" data-setting-key="privacy.ignoreUniversal">
          <SettingsField
            label={t('clipboardIgnoreUniversal')}
            subtitle={t('clipboardIgnoreUniversalNote')}
            labelId="clipboard-ignore-universal-label"
            t={t}
          >
            <input
              className="settings-checkbox"
              id="clipboard-ignore-universal"
              type="checkbox"
              aria-labelledby="clipboard-ignore-universal-label"
              aria-description={t('clipboardIgnoreUniversalNote')}
              checked={ignoreUniversal}
              disabled={!state.options}
              aria-disabled={savingPreset === 'universal' || undefined}
              onChange={(event) => { if (!pending.current) void toggleUniversalClipboard(event.target.checked); }}
            />
          </SettingsField>
        </div>
        {presetError && <p className="clipboard-setting-note" role="alert">{t(presetError)}</p>}
      </div>

      <div className="clipboard-ignore-block" data-setting-key="privacy.excludedApps">
        <SettingsField
          label={t('clipboardExcludedAppsHeading')}
          subtitle={t('clipboardExcludedAppsDescription')}
          labelId="clipboard-excluded-heading"
          className="clipboard-ignore-row"
          t={t}
        >
          <button
            type="button"
            ref={add}
            className="settings-action clipboard-icon-button clipboard-ignore-add"
            disabled={!apps}
            aria-disabled={busy || undefined}
            title={t('clipboardAddApp')}
            aria-label={t('clipboardAddApp')}
            aria-description={t('clipboardExcludedAppsDescription')}
            onClick={() => void change()}
          >
            <Plus aria-hidden="true" />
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
              {duplicate && <ClipboardSettingTip label={t('clipboardAboutExcludedApp').replace('{app}', identity)} text={bundleId} />}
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
        {error && <p className="clipboard-setting-note" role="alert">{t('clipboardManageAppsFailed')}</p>}
      </div>

      <IgnoreRuleBlock
        settingKey="privacy.ignoredTypes"
        headingId="clipboard-ignored-types-heading"
        heading={t('clipboardIgnoredTypesHeading')}
        note={t('clipboardIgnoredTypesNote')}
        tipLabel={t('shortcutHintLabel').replace('{title}', t('clipboardIgnoredTypesHeading'))}
        addLabel={t('clipboardAddType')}
        resetLabel={t('clipboardResetTypes')}
        resetDisabled={isDefaultIgnoredTypes}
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
        onReset={resetTypes}
      />

      <IgnoreRuleBlock
        settingKey="privacy.ignoredRegex"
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
    </div>}
  </section>;
}

function IgnoreRuleBlock({
  settingKey, headingId, heading, note, tipLabel, addLabel, resetLabel, resetDisabled, submitLabel, placeholder, items, removeLabel, editLabel,
  open, onOpenChange, draft, onDraftChange, error, onClearError, ready, busy, onSubmit, onEdit, onRemove, onReset,
}: {
  settingKey?: string; headingId: string; heading: string; note: string; tipLabel: string; addLabel: string; resetLabel?: string; resetDisabled?: boolean; submitLabel: string; placeholder: string;
  items: string[]; removeLabel: (value: string) => string; editLabel?: (value: string) => string; open: boolean; onOpenChange: (open: boolean) => void;
  draft: string; onDraftChange: (value: string) => void; error: string | null; onClearError?: () => void; ready: boolean; busy: boolean;
  onSubmit: () => Promise<boolean>; onEdit?: (oldValue: string, nextValue: string) => Promise<boolean>; onRemove: (value: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) => Promise<void>; onReset?: () => Promise<void>;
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
  const editFlushRef = useRef<() => 'ok' | Promise<'ok'>>(() => 'ok');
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

  return <div className="clipboard-ignore-block" data-setting-key={settingKey}>
    <div className="settings-field clipboard-ignore-row">
      <div className="settings-field-main">
        <div className="settings-field-label-row settings-shortcut-name">
          <span id={headingId} className="settings-field-content">{heading}</span>
          <SettingHintTip label={tipLabel} text={note} />
        </div>
      </div>
      {onReset ? <div className="settings-field-actions">
        <button type="button" className="settings-action clipboard-icon-button clipboard-ignore-reset"
          title={resetLabel} aria-label={resetLabel}
          disabled={!ready || resetDisabled} aria-disabled={busy || undefined}
          onMouseDown={(event) => { event.preventDefault(); }}
          onClick={() => { if (!busy) void onReset(); }}><RotateCcw aria-hidden="true" /></button>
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
      </div> : <button type="button" ref={addButton} className="settings-action clipboard-icon-button clipboard-ignore-add"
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
        }}><Plus aria-hidden="true" /></button>}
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
  t,
  onSave,
  onError,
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
  t: Translate;
  onSave: (value: number) => Promise<void>;
  onError: (failed: boolean) => void;
}) {
  const { invalid, restored, inputProps } = useAutoSaveNumberSetting({
    saved,
    min,
    max,
    enabled: available && ready,
    onSave,
    onError,
  });

  const noteId = `${id}-note`;

  return <div className="settings-search-row" data-setting-key={settingKey}>
    <SettingsField htmlFor={id} label={label} hint={help} t={t}>
      {available && ready ? <div className="settings-history-limit">
        <input id={id} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={3} className="settings-text-input"
          aria-describedby={invalid || restored ? noteId : undefined}
          aria-description={help}
          {...inputProps} />
        <span className="settings-input-unit">{unit}</span>
      </div> : <span className="settings-badge">—</span>}
    </SettingsField>
    {(invalid || restored) && <p id={noteId} className="clipboard-setting-note" role={invalid ? 'alert' : 'status'}>
      {formatNumberRangeNote(t, invalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', min, max)}
    </p>}
  </div>;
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
      t={t}
      onSave={saveTextLimit}
      onError={setSaveError}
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
      t={t}
      onSave={saveImageLimit}
      onError={setSaveError}
    />
    {saveError && <p className="clipboard-setting-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
  </>;
}

function ImageHeightField({ t, savedHeight, available, locale, resetToken, onNonDefaultChange }: {
  t: Translate;
  savedHeight: number;
  available: boolean;
  locale: string;
  resetToken?: number;
  onNonDefaultChange?: (nonDefault: boolean) => void;
}) {
  const [localSaved, setLocalSaved] = useState(savedHeight);
  const [saveFailed, setSaveFailed] = useState(false);
  useEffect(() => { setLocalSaved(savedHeight); }, [savedHeight]);
  useEffect(() => { setSaveFailed(false); }, [locale, resetToken]);

  const { dirty, invalid, restored, inputProps } = useAutoSaveNumberSetting({
    saved: localSaved,
    min: MIN_CLIPBOARD_IMAGE_HEIGHT,
    max: MAX_CLIPBOARD_IMAGE_HEIGHT,
    enabled: available,
    resetToken,
    onSave: async (value) => {
      await invoke('records_image_height_set', { height: value });
      setLocalSaved(value);
    },
    onError: setSaveFailed,
  });

  const nonDefault = dirty || localSaved !== DEFAULT_CLIPBOARD_IMAGE_HEIGHT;
  useEffect(() => {
    onNonDefaultChange?.(nonDefault);
  }, [nonDefault, onNonDefaultChange]);

  const noteId = 'clipboard-image-height-note';

  return <div className="settings-search-row" data-setting-key="clipboard.imageHeight">
    <SettingsField htmlFor="clipboard-image-height" label={t('clipboardImageHeight')} hint={t('clipboardImageHeightHelp')} t={t}>
      {available ? <div className="settings-history-limit">
        <input id="clipboard-image-height" type="text" inputMode="numeric" pattern="[0-9]+" maxLength={4} className="settings-text-input"
          aria-describedby={invalid || restored ? noteId : undefined}
          aria-description={t('clipboardImageHeightHelp')}
          {...inputProps} />
        <span className="settings-input-unit">px</span>
      </div> : <span className="settings-badge">—</span>}
    </SettingsField>
    {(invalid || restored) && <p id={noteId} className="settings-field-note" role={invalid ? 'alert' : 'status'}>
      {formatNumberRangeNote(t, invalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', MIN_CLIPBOARD_IMAGE_HEIGHT, MAX_CLIPBOARD_IMAGE_HEIGHT)}
    </p>}
    {saveFailed && <p className="settings-field-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
  </div>;
}

export function ClipboardReuseSettings({
  t,
  state,
  available,
  platformAvailable,
  quickPasteAvailable,
  soundFeedbackAvailable,
  storageUnavailable = false,
  locale,
  recordsOpenFocus,
  imageHeight,
  search,
  command,
}: {
  t: Translate;
  state: OptionsState;
  available?: boolean;
  platformAvailable: boolean;
  quickPasteAvailable?: boolean;
  soundFeedbackAvailable?: boolean;
  storageUnavailable?: boolean;
  locale: string;
  recordsOpenFocus: RecordsOpenFocus;
  imageHeight: number;
  search: ClipboardSearchOptions;
  command: ViewProps['command'];
}) {
  const [openMenu, setOpenMenu] = useState<'focus' | 'pasteFormat' | 'leftClick' | 'middleClick' | 'deleteConfirm' | null>(null);
  const [savingField, setSavingField] = useState<'pasteFormat' | 'leftClick' | 'middleClick' | 'autoPreview' | 'promoteOnPaste' | 'deleteConfirm' | 'keepSearchOnHide' | 'keepFilterOnHide' | 'soundFeedback' | 'showInvisibleCharacters' | null>(null);
  const [behaviorError, setBehaviorError] = useState(false);
  const [behaviorResetToken, setBehaviorResetToken] = useState(0);
  const [imageHeightNonDefault, setImageHeightNonDefault] = useState(imageHeight !== DEFAULT_CLIPBOARD_IMAGE_HEIGHT);
  const behaviorPending = useRef(false);
  const id = useId();
  const options = state.options;
  const canConfigurePreview = available ?? platformAvailable;
  const canConfigureQuickPaste = platformAvailable && (quickPasteAvailable ?? true);
  const canConfigureSoundFeedback = canConfigurePreview && (soundFeedbackAvailable ?? true);
  const leftClickAction = normalizeClipboardLeftClickAction(options?.leftClickAction);
  const middleClickAction = normalizeClipboardMiddleClickAction(options?.middleClickAction);
  const deleteConfirmPolicy = normalizeDeleteConfirmPolicy(options?.deleteConfirmPolicy);
  const promoteOnPaste = options?.promoteOnPaste !== false;
  const keepSearchOnHide = Boolean(options?.keepSearchOnHide);
  const keepFilterOnHide = Boolean(options?.keepFilterOnHide);
  const soundFeedbackEnabled = Boolean(options?.soundFeedbackEnabled);
  const showInvisibleCharacters = Boolean(options?.showInvisibleCharacters);
  const quickPasteSlotCount = normalizeQuickPasteSlotCount(options?.quickPasteSlotCount);
  const hoverPreviewEnabled = Boolean(options?.hoverPreviewEnabled);
  const savedDelay = options?.hoverPreviewDelayMs ?? DEFAULT_HOVER_PREVIEW_DELAY_MS;

  useEffect(() => { setOpenMenu(null); }, [locale]);

  const {
    dirty: delayDirty,
    invalid: delayInvalid,
    restored: delayRestored,
    reset: resetDelay,
    inputProps: delayInputProps,
  } = useAutoSaveNumberSetting({
    saved: savedDelay,
    min: 0,
    max: MAX_HOVER_PREVIEW_DELAY_MS,
    enabled: canConfigurePreview && Boolean(options) && hoverPreviewEnabled,
    resetToken: behaviorResetToken,
    onSave: async (value) => {
      await invoke('clipboard_behavior_set', { hoverPreviewDelayMs: value });
      state.setOptions((previous) => previous && { ...previous, hoverPreviewDelayMs: value });
    },
    onError: setBehaviorError,
  });

  const {
    dirty: quickPasteDirty,
    invalid: quickPasteInvalid,
    restored: quickPasteRestored,
    inputProps: quickPasteInputProps,
  } = useAutoSaveNumberSetting({
    saved: quickPasteSlotCount,
    min: MIN_QUICK_PASTE_SLOT_COUNT,
    max: MAX_QUICK_PASTE_SLOT_COUNT,
    enabled: canConfigureQuickPaste && Boolean(options),
    resetToken: behaviorResetToken,
    onSave: async (value) => {
      await invoke('clipboard_behavior_set', { quickPasteSlotCount: value });
      state.setOptions((previous) => previous && { ...previous, quickPasteSlotCount: value });
    },
    onError: setBehaviorError,
  });

  const isDefaultBehavior = Boolean(options)
    && recordsOpenFocus === 'list'
    && !imageHeightNonDefault
    && search.mode === defaultClipboardSearch.mode
    && (!platformAvailable || !options?.pasteAsPlainText)
    && leftClickAction === DEFAULT_LEFT_CLICK_ACTION
    && middleClickAction === DEFAULT_MIDDLE_CLICK_ACTION
    && !hoverPreviewEnabled
    && savedDelay === DEFAULT_HOVER_PREVIEW_DELAY_MS
    && !delayDirty
    && (options?.linkPreviewEnabled !== false)
    && promoteOnPaste
    && deleteConfirmPolicy === DEFAULT_DELETE_CONFIRM_POLICY
    && !keepSearchOnHide
    && !keepFilterOnHide
    && quickPasteSlotCount === DEFAULT_QUICK_PASTE_SLOT_COUNT
    && !quickPasteDirty
    && (!canConfigureSoundFeedback || !soundFeedbackEnabled)
    && !showInvisibleCharacters;

  async function changeBehavior(
    field: 'pasteFormat' | 'leftClick' | 'middleClick' | 'autoPreview' | 'promoteOnPaste' | 'deleteConfirm' | 'keepSearchOnHide' | 'keepFilterOnHide' | 'soundFeedback' | 'showInvisibleCharacters',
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
    if ('soundFeedbackEnabled' in next && next.soundFeedbackEnabled === soundFeedbackEnabled) return;
    if ('showInvisibleCharacters' in next && next.showInvisibleCharacters === showInvisibleCharacters) return;
    behaviorPending.current = true;
    setSavingField(field);
    setBehaviorError(false);
    try {
      await invoke('clipboard_behavior_set', next);
      state.setOptions((previous) => previous && { ...previous, ...next });
      if ('hoverPreviewEnabled' in next && !next.hoverPreviewEnabled) {
        resetDelay();
      }
    } catch { setBehaviorError(true); }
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
  const quickPasteUnavailable = <span className="settings-badge">{canConfigureQuickPaste ? '—' : unavailableLabel}</span>;
  const previewUnavailable = <span className="settings-badge">{canConfigurePreview ? '—' : unavailableLabel}</span>;
  const toggleBehaviorMenu = (menu: 'pasteFormat' | 'leftClick' | 'middleClick' | 'deleteConfirm') => (next: boolean) => {
    if (!next || !behaviorPending.current) setOpenMenu(next ? menu : null);
  };
  const renderBehaviorCheckbox = (
    settingKey: string,
    slug: string,
    label: string,
    field: 'autoPreview' | 'promoteOnPaste' | 'keepSearchOnHide' | 'keepFilterOnHide' | 'soundFeedback' | 'showInvisibleCharacters',
    checked: boolean,
    buildNext: (checked: boolean) => ClipboardBehaviorSetParams,
    fieldAvailable = canConfigurePreview,
  ) => (
    <div className="settings-search-row" data-setting-key={settingKey}>
      <SettingsField
        label={label}
        labelId={`${id}-${slug}-label`}
        t={t}
      >
        {fieldAvailable && options
          ? <input
              id={`${id}-${slug}`}
              type="checkbox"
              className="settings-checkbox clipboard-behavior-checkbox"
              aria-labelledby={`${id}-${slug}-label`}
              checked={checked}
              aria-disabled={savingField === field || undefined}
              onChange={(event) => { if (!behaviorPending.current) void changeBehavior(field, buildNext(event.target.checked)); }}
            />
          : <span className="settings-badge">{fieldAvailable ? '—' : unavailableLabel}</span>}
      </SettingsField>
    </div>
  );

  return <section aria-labelledby="clipboard-behavior-heading">
    <div className="settings-section-heading clipboard-section-heading">
      <h2 id="clipboard-behavior-heading">{t('clipboardDisplayBehavior')}</h2>
      <SectionResetAction
        t={t}
        section="clipboardBehavior"
        sectionTitle={t('clipboardDisplayBehavior')}
        disabled={!canConfigurePreview || !options || isDefaultBehavior}
        onAfterReset={() => {
          setBehaviorError(false);
          setOpenMenu(null);
          setBehaviorResetToken((value) => value + 1);
          state.refresh?.();
        }}
      />
    </div>
    <div className="settings-group">
      <div className="settings-search-row" data-setting-key="clipboard.openFocus">
        <SettingsField htmlFor="records-open-focus" label={t('recordsOpenFocus')} t={t}>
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

      <ImageHeightField t={t} savedHeight={imageHeight} available={canConfigurePreview} locale={locale} resetToken={behaviorResetToken} onNonDefaultChange={setImageHeightNonDefault} />

      <div className="settings-search-row" data-setting-key="clipboard.searchRule">
        <ClipboardSearchRuleRow t={t} search={search} available={canConfigurePreview} storageUnavailable={storageUnavailable} locale={locale} />
      </div>

      <div className="settings-search-row" data-setting-key="clipboard.pasteFormat">
        <SettingsField label={t('clipboardPasteFormat')} t={t} className="clipboard-option-row">
          {platformAvailable && options ? <div className="clipboard-picker" data-pending={savingField === 'pasteFormat' || undefined}>
            <SearchableDropdown
              value={options.pasteAsPlainText ? 'plain' : 'original'}
              label={t('clipboardPasteFormat')}
              items={pasteFormats}
              t={t}
              settings
              searchable={false}
              side="top"
              menuWidth={218}
              open={openMenu === 'pasteFormat'}
              onOpenChange={toggleBehaviorMenu('pasteFormat')}
              onChange={(value) => void changeBehavior('pasteFormat', { pasteAsPlainText: value === 'plain' })}
            />
          </div> : unavailable}
        </SettingsField>
      </div>

      <div className="settings-search-row" data-setting-key="clipboard.leftClickAction">
        <SettingsField label={t('clipboardLeftClickAction')} t={t} className="clipboard-option-row">
          {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'leftClick' || undefined}>
            <SearchableDropdown
              value={leftClickAction}
              label={t('clipboardLeftClickAction')}
              items={leftClickActionItems}
              t={t}
              settings
              searchable={false}
              side="top"
              menuWidth={218}
              open={openMenu === 'leftClick'}
              onOpenChange={toggleBehaviorMenu('leftClick')}
              onChange={(value) => void changeBehavior('leftClick', { leftClickAction: value as ClipboardLeftClickAction })}
            />
          </div> : previewUnavailable}
        </SettingsField>
      </div>

      <div className="settings-search-row" data-setting-key="clipboard.middleClickAction">
        <SettingsField label={t('clipboardMiddleClickAction')} t={t} className="clipboard-option-row">
          {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'middleClick' || undefined}>
            <SearchableDropdown
              value={middleClickAction}
              label={t('clipboardMiddleClickAction')}
              items={middleClickActionItems}
              t={t}
              settings
              searchable={false}
              side="top"
              menuWidth={200}
              open={openMenu === 'middleClick'}
              onOpenChange={toggleBehaviorMenu('middleClick')}
              onChange={(value) => void changeBehavior('middleClick', { middleClickAction: value as ClipboardMiddleClickAction })}
            />
          </div> : previewUnavailable}
        </SettingsField>
      </div>

      <div className="settings-search-row" data-setting-key="clipboard.deleteConfirmPolicy">
        <SettingsField label={t('clipboardDeleteConfirmPolicy')} t={t} className="clipboard-option-row">
          {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'deleteConfirm' || undefined}>
            <SearchableDropdown
              value={deleteConfirmPolicy}
              label={t('clipboardDeleteConfirmPolicy')}
              items={deleteConfirmPolicyItems}
              t={t}
              settings
              searchable={false}
              side="top"
              menuWidth={228}
              open={openMenu === 'deleteConfirm'}
              onOpenChange={toggleBehaviorMenu('deleteConfirm')}
              onChange={(value) => void changeBehavior('deleteConfirm', { deleteConfirmPolicy: value as DeleteConfirmPolicy })}
            />
          </div> : previewUnavailable}
        </SettingsField>
      </div>

      <div className="settings-search-row" data-setting-key="clipboard.quickPasteSlots">
        <SettingsField
          htmlFor={`${id}-quick-paste-slots`}
          label={t('clipboardQuickPasteSlots')}
          hint={t('clipboardQuickPasteSlotsHelp')}
          t={t}
        >
          {canConfigureQuickPaste && options ? <div className="settings-history-limit">
            <input
              id={`${id}-quick-paste-slots`}
              type="text"
              inputMode="numeric"
              pattern="[0-9]+"
              maxLength={1}
              className="settings-text-input"
              aria-describedby={quickPasteInvalid || quickPasteRestored ? `${id}-quick-paste-slots-note` : undefined}
              aria-description={t('clipboardQuickPasteSlotsHelp')}
              {...quickPasteInputProps}
            />
          </div> : quickPasteUnavailable}
        </SettingsField>
        {(quickPasteInvalid || quickPasteRestored) && <p id={`${id}-quick-paste-slots-note`} className="clipboard-setting-note" role={quickPasteInvalid ? 'alert' : 'status'}>
          {formatNumberRangeNote(t, quickPasteInvalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', MIN_QUICK_PASTE_SLOT_COUNT, MAX_QUICK_PASTE_SLOT_COUNT)}
        </p>}
      </div>

      {renderBehaviorCheckbox('clipboard.promoteOnPaste', 'promote-on-paste', t('clipboardPromoteOnPaste'), 'promoteOnPaste', promoteOnPaste, (checked) => ({ promoteOnPaste: checked }))}
      {renderBehaviorCheckbox('clipboard.keepSearchOnHide', 'keep-search-on-hide', t('clipboardKeepSearchOnHide'), 'keepSearchOnHide', keepSearchOnHide, (checked) => ({ keepSearchOnHide: checked }))}
      {renderBehaviorCheckbox('clipboard.keepFilterOnHide', 'keep-filter-on-hide', t('clipboardKeepFilterOnHide'), 'keepFilterOnHide', keepFilterOnHide, (checked) => ({ keepFilterOnHide: checked }))}
      {renderBehaviorCheckbox('clipboard.soundFeedback', 'sound-feedback', t('clipboardSoundFeedback'), 'soundFeedback', soundFeedbackEnabled, (checked) => ({ soundFeedbackEnabled: checked }), canConfigureSoundFeedback)}
      {renderBehaviorCheckbox('clipboard.showInvisibleCharacters', 'show-invisible-characters', t('clipboardShowInvisibleCharacters'), 'showInvisibleCharacters', showInvisibleCharacters, (checked) => ({ showInvisibleCharacters: checked }))}
      {renderBehaviorCheckbox('clipboard.autoPreview', 'auto-preview', t('clipboardAutoPreview'), 'autoPreview', hoverPreviewEnabled, (checked) => ({ hoverPreviewEnabled: checked }))}

      <div className="settings-search-row" data-setting-key="clipboard.previewDelay">
        <SettingsField
          htmlFor={`${id}-preview-delay`}
          label={t('clipboardPreviewDelay')}
          hint={t('clipboardPreviewDelayHelp')}
          dimmed={canConfigurePreview && Boolean(options) && !hoverPreviewEnabled}
          className="settings-preview-delay"
          t={t}
        >
          {canConfigurePreview && options ? <div className="settings-history-limit">
            <input
              id={`${id}-preview-delay`}
              type="text"
              inputMode="numeric"
              pattern="[0-9]+"
              maxLength={5}
              className="settings-text-input"
              disabled={!hoverPreviewEnabled}
              aria-describedby={delayInvalid || delayRestored ? `${id}-preview-delay-note` : undefined}
              aria-description={t('clipboardPreviewDelayHelp')}
              {...delayInputProps}
            />
            <span className="settings-input-unit">ms</span>
          </div> : <span className="settings-badge">{canConfigurePreview ? '—' : unavailableLabel}</span>}
        </SettingsField>
        {(delayInvalid || delayRestored) && <p id={`${id}-preview-delay-note`} className="clipboard-setting-note" role={delayInvalid ? 'alert' : 'status'}>
          {formatNumberRangeNote(t, delayInvalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', 0, MAX_HOVER_PREVIEW_DELAY_MS)}
        </p>}
      </div>
      <div className="settings-search-row" data-setting-key="clipboard.linkPreviews">
        <ClipboardLinkPreviewRow t={t} state={state} available={canConfigurePreview} storageUnavailable={storageUnavailable} />
      </div>
      {behaviorError && <p className="clipboard-setting-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
    </div>
  </section>;
}

export function ClipboardLinkPreviewRow({ t, state, available, storageUnavailable = false }: {
  t: Translate;
  state: OptionsState;
  available: boolean;
  storageUnavailable?: boolean;
}) {
  const id = useId();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState(false);
  const pending = useRef(false);
  const options = state.options;
  const linkPreviewEnabled = options?.linkPreviewEnabled !== false;
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');

  async function changeLinkPreview(enabled: boolean) {
    if (!options || pending.current) return;
    if (enabled === (options.linkPreviewEnabled !== false)) return;
    pending.current = true;
    setSaving(true);
    setError(false);
    try {
      await invoke('clipboard_link_preview_set', { enabled });
      state.setOptions((previous) => previous && { ...previous, linkPreviewEnabled: enabled });
    } catch { setError(true); }
    finally { pending.current = false; setSaving(false); }
  }

  return <>
    <SettingsField
      label={t('clipboardLinkPreviews')}
      subtitle={t('clipboardLinkPreviewsSubtitle')}
      hint={t('clipboardLinkPreviewsHelp')}
      labelId={`${id}-link-preview-label`}
      t={t}
    >
      {available && options
        ? <input
            id={`${id}-link-preview`}
            type="checkbox"
            className="settings-checkbox clipboard-behavior-checkbox"
            aria-labelledby={`${id}-link-preview-label`}
            aria-description={t('clipboardLinkPreviewsHelp')}
            checked={linkPreviewEnabled}
            aria-disabled={saving || undefined}
            onChange={(event) => { if (!pending.current) void changeLinkPreview(event.target.checked); }}
          />
        : <span className="settings-badge">{available ? '—' : unavailableLabel}</span>}
    </SettingsField>
    {error && <p className="clipboard-setting-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
  </>;
}
