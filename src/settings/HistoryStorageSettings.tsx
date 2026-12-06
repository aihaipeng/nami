import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  Check,
  FolderOpen,
  FolderSync,
  RotateCcw,
} from 'lucide-react';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import type { ClipboardControls } from '../shared/clipboardShortcuts';
import type { MessageKey, Translate } from '../shared/i18n';
import {
  RESTORED_NOTICE_MS,
  SETTINGS_AUTO_SAVE_DELAY_MS,
  formatNumberRangeNote,
  parseNumberInRange,
  registerSettingsFlush,
} from './autoSave';
import { BackupSettings } from './BackupSettings';
import { SectionResetConfirmDialog } from './ClipboardOptions';
import { SettingsDialog } from './SettingsDialog';
import { SettingsField } from './SettingsField';
import { SettingHintTip } from './SettingHintTip';
import { errorCode } from './ShortcutCapture';
import {
  type CleanupBusyKind,
  useStorageTaskSnapshot,
  useStorageTaskStore,
} from './storageTaskState';

type Policy = {
  limit: number;
  maxAgeDays?: number;
  maxStorageMb?: number;
  autoCleanupIntervalHours: number;
};
type CategoryUsage = { bytes: number; count: number };
type StorageBreakdown = { text: CategoryUsage; image: CategoryUsage; files: CategoryUsage };
type StorageUpdate = { bytes: number; breakdown?: StorageBreakdown; cacheBytes?: number };
type Storage = Policy & StorageUpdate;
type StorageUpdatePayload = number | StorageUpdate;
type Preview = { count: number; token: string; categories?: [number, number, number]; cacheBytes?: number };
type StorageLocationInfo = {
  dataDir: string;
  defaultDataDir: string;
  isCustomDataDir: boolean;
  logDir: string;
};
type CleanupApplyResult = {
  removed: number;
  reclaimedBytes?: number;
  cacheCleared?: boolean;
  mediaCleanupFailed: boolean;
};

function mergeStorageUpdate(base: Storage, update: StorageUpdate): Storage {
  return {
    ...base,
    bytes: update.bytes,
    ...(update.breakdown ? { breakdown: update.breakdown } : {}),
    ...(update.cacheBytes !== undefined ? { cacheBytes: update.cacheBytes } : {}),
  };
}

function formatManualCleanupMessage(
  result: CleanupApplyResult,
  locale: string,
  number: Intl.NumberFormat,
  t: Translate,
): string | null {
  const reclaimed = storageSize(result.reclaimedBytes ?? 0, locale);
  if (result.removed > 0 && result.cacheCleared) {
    const key = result.removed === 1 ? 'storageManualCleanedOneWithCache' : 'storageManualCleanedWithCache';
    return t(key).replace('{count}', number.format(result.removed)).replace('{size}', reclaimed);
  }
  if (result.removed > 0) {
    const key = result.removed === 1 ? 'storageManualCleanedOne' : 'storageManualCleaned';
    return t(key).replace('{count}', number.format(result.removed)).replace('{size}', reclaimed);
  }
  if (result.cacheCleared) {
    return t('storageManualCleanedCache').replace('{size}', reclaimed);
  }
  return null;
}

const categories = ['clipboardCleanupOrdinary', 'clipboardCleanupFavorites', 'clipboardCleanupPinned'] as const;
const breakdownKinds = [
  { key: 'text', label: 'text' },
  { key: 'image', label: 'clipboardImages' },
  { key: 'files', label: 'clipboardFiles' },
] as const;
const CLEANUP_NOTICE_MS = 5000;
const CLEANUP_DONE_MS = 1800;
const MAX_STORAGE_MB = 100_000;
const DEFAULT_HISTORY_POLICY: Policy = { limit: 500, autoCleanupIntervalHours: 1 };
type PolicyField = 'age' | 'limit' | 'storageLimit' | 'interval';

function PolicyNumberField({
  settingKey,
  inputId,
  noteId,
  label,
  help,
  unit,
  maxLength,
  max,
  available,
  busy,
  current,
  draft,
  valid,
  invalid,
  parsed,
  restored,
  number,
  t,
  onSubmit,
  onFocus,
  onChange,
  onRestore,
  onClear,
  onStep,
}: {
  settingKey: string;
  inputId: string;
  noteId: string;
  label: string;
  help: string;
  unit: string;
  maxLength: number;
  max: number;
  available: boolean;
  busy: boolean;
  current: number;
  draft: string | null;
  valid: boolean;
  invalid: boolean;
  parsed: number;
  restored: boolean;
  number: Intl.NumberFormat;
  t: Translate;
  onSubmit: () => void;
  onFocus: () => void;
  onChange: (value: string) => void;
  onRestore: () => void;
  onClear: () => void;
  onStep: (event: KeyboardEvent<HTMLInputElement>) => void;
}) {
  return <div className="settings-search-row" data-setting-key={settingKey}>
    <form noValidate className="settings-field" onSubmit={(event) => { event.preventDefault(); onSubmit(); }}>
      <div className="settings-field-main">
        <div className="settings-field-label-row settings-shortcut-name">
          <label className="settings-field-content" htmlFor={inputId}>{label}</label>
          <SettingHintTip label={t('shortcutHintLabel').replace('{title}', label)} text={help} />
        </div>
      </div>
      {available ? <div className="settings-history-limit">
        <input id={inputId} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={maxLength} className="settings-text-input"
          value={draft ?? String(current)} readOnly={busy} aria-invalid={invalid || undefined}
          aria-describedby={invalid || restored ? noteId : undefined}
          aria-description={help}
          onFocus={onFocus}
          onChange={(event) => onChange(event.target.value)}
          onBlur={() => {
            if (draft === null) return;
            if (!valid) onRestore();
            else if (parsed === current) onClear();
          }}
          onKeyDown={onStep} />
        <span className="settings-input-unit">{unit}</span>
      </div> : <span className="settings-badge">—</span>}
    </form>
    {(invalid || restored) && <p id={noteId} className="settings-field-note" role={invalid ? 'alert' : 'status'}>
      {formatNumberRangeNote(t, invalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', 0, max, number)}
    </p>}
  </div>;
}

function storageSize(bytes: number, locale: string) {
  if (bytes < 1000) return `${bytes} B`;
  let value = bytes;
  const formatter = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 });
  for (const unit of ['KB', 'MB', 'GB', 'TB'] as const) {
    value /= 1000;
    if (value < 1000 || unit === 'TB') return `${formatter.format(value)} ${unit}`;
  }
  return `${bytes} B`;
}

function migrationErrorKey(error: unknown): MessageKey {
  const code = errorCode(error);
  if (code === 'storage_dir_same') return 'storageDirSame';
  if (code === 'storage_dir_nested') return 'storageDirNested';
  if (code === 'storage_dir_not_empty') return 'storageDirNotEmpty';
  if (code === 'storage_dir_unwritable') return 'storageDirUnwritable';
  return 'storageDirMigrateFailed';
}

export type HistoryStorageSettingsProps = {
  t: Translate;
  available: boolean;
  storageUnavailable?: boolean;
  locationsAvailable: boolean;
  locationsWritable?: boolean;
  backupAvailable: boolean;
  native?: boolean;
  canClearSystemClipboard?: boolean;
  clipboardControls?: Pick<ClipboardControls, 'clearOnQuit' | 'clearSystemClipboardOnHistoryClear'>;
  locale: string;
  activity?: ActivityTracker;
};

export function HistoryStorageSettings({
  t,
  available,
  storageUnavailable = false,
  locationsAvailable,
  locationsWritable = locationsAvailable,
  backupAvailable,
  native = true,
  canClearSystemClipboard,
  clipboardControls,
  locale,
  activity,
}: HistoryStorageSettingsProps) {
  const id = useId();
  const storageTasks = useStorageTaskStore();
  const taskState = useStorageTaskSnapshot(storageTasks);
  const locationBusy = taskState.locationBusy;
  const locationFeedback = taskState.locationFeedback;
  const busy = taskState.cleanupBusy !== null;
  const feedback = taskState.cleanupFeedback;
  const [storage, setStorage] = useState<Storage>();
  const [storageError, setStorageError] = useState(false);
  const [location, setLocation] = useState<StorageLocationInfo>();
  const [locationError, setLocationError] = useState(false);
  const [cleanupNotice, setCleanupNotice] = useState<string | null>(null);
  const [cleanupDone, setCleanupDone] = useState(false);
  const [storageVersion, setStorageVersion] = useState(0);
  const [locationVersion, setLocationVersion] = useState(0);
  const [limitDraft, setLimitDraft] = useState<string | null>(null);
  const [ageDraft, setAgeDraft] = useState<string | null>(null);
  const [storageLimitDraft, setStorageLimitDraft] = useState<string | null>(null);
  const [intervalDraft, setIntervalDraft] = useState<string | null>(null);
  const [draftRevision, setDraftRevision] = useState(0);
  const [restoredField, setRestoredField] = useState<PolicyField | null>(null);
  const [cleanup, setCleanup] = useState<(Preview & { policy: Policy | null; sectionReset?: boolean })>();
  const [mask, setMask] = useState(0);
  const [clearCache, setClearCache] = useState(false);
  const [savingQuitField, setSavingQuitField] = useState<'clearOnQuit' | 'clearSystemClipboard' | null>(null);
  const [quitFieldError, setQuitFieldError] = useState(false);
  const [retentionResetOpen, setRetentionResetOpen] = useState(false);
  const [retentionResetBusy, setRetentionResetBusy] = useState(false);
  const [retentionResetError, setRetentionResetError] = useState(false);
  const retentionResetPending = useRef(false);
  const quitFieldPending = useRef(false);
  const pending = useRef(false);
  const mounted = useRef(false);
  const storageRequestSeq = useRef(0);
  const locationRequestSeq = useRef(0);
  const latestStorageEventSeq = useRef(0);
  const latestStorageEvent = useRef<StorageUpdate | null>(null);
  const policyAutoSaveTimer = useRef<number | null>(null);
  const restoreTimer = useRef<number | null>(null);
  const manualCleanupButton = useRef<HTMLButtonElement>(null);
  const clickingManualCleanup = useRef(false);
  const resetRetentionButton = useRef<HTMLButtonElement>(null);
  const clickingResetRetention = useRef(false);
  const activityRef = useRef(activity);
  activityRef.current = activity;
  const inFlightPolicy = useRef<Promise<'ok' | 'blocked'> | null>(null);

  const currentLimit = storage?.limit ?? 500;
  const currentAge = storage?.maxAgeDays ?? 0;
  const currentStorageMb = storage?.maxStorageMb ?? 0;
  const currentInterval = storage?.autoCleanupIntervalHours ?? 1;
  const clearOnQuit = Boolean(clipboardControls?.clearOnQuit);
  const clearSystemClipboardOnHistoryClear = Boolean(clipboardControls?.clearSystemClipboardOnHistoryClear);
  const clearSystemClipboardAvailable = canClearSystemClipboard ?? (available && native);

  const { parsed: parsedLimit, valid: limitValid, invalid: limitInvalid } = parseNumberInRange(limitDraft, 0, 1_000_000);
  const canSaveLimit = limitValid && parsedLimit !== currentLimit;

  const { parsed: parsedAge, valid: ageValid, invalid: ageInvalid } = parseNumberInRange(ageDraft, 0, 3650);
  const canSaveAge = ageValid && parsedAge !== currentAge;

  const { parsed: parsedStorageMb, valid: storageMbValid, invalid: storageMbInvalid } = parseNumberInRange(storageLimitDraft, 0, MAX_STORAGE_MB);
  const canSaveStorageMb = storageMbValid && parsedStorageMb !== currentStorageMb;

  const { parsed: parsedInterval, valid: intervalValid, invalid: intervalInvalid } = parseNumberInRange(intervalDraft, 0, 720);
  const canSaveInterval = intervalValid && parsedInterval !== currentInterval;

  const hasInvalidDraft = limitInvalid || ageInvalid || storageMbInvalid || intervalInvalid;
  const hasValidPolicyChange = canSaveLimit || canSaveAge || canSaveStorageMb || canSaveInterval;
  const isDefaultRetention = currentLimit === DEFAULT_HISTORY_POLICY.limit
    && currentAge === 0
    && currentStorageMb === 0
    && currentInterval === DEFAULT_HISTORY_POLICY.autoCleanupIntervalHours
    && !clearOnQuit
    && (!clearSystemClipboardAvailable || !clearSystemClipboardOnHistoryClear)
    && !hasInvalidDraft
    && !hasValidPolicyChange;

  function clearPolicyAutoSave() {
    if (policyAutoSaveTimer.current !== null) {
      window.clearTimeout(policyAutoSaveTimer.current);
      policyAutoSaveTimer.current = null;
    }
  }

  function clearRestoredField(field?: PolicyField) {
    if (field && restoredField !== field) return;
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
    setRestoredField(null);
  }

  function showRestoredField(field: PolicyField) {
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
    }
    setRestoredField(field);
    restoreTimer.current = window.setTimeout(() => {
      restoreTimer.current = null;
      setRestoredField(null);
    }, RESTORED_NOTICE_MS);
  }

  const number = new Intl.NumberFormat(locale);
  const storageHelp = t('clipboardStorageUsedHelp');
  const breakdown = storage?.breakdown;
  const cacheBytes = storage?.cacheBytes ?? 0;
  const breakdownTotal = breakdown ? breakdown.text.bytes + breakdown.image.bytes + breakdown.files.bytes + cacheBytes : 0;

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (!cleanupNotice) return;
    const timer = window.setTimeout(() => { setCleanupNotice(null); }, CLEANUP_NOTICE_MS);
    return () => window.clearTimeout(timer);
  }, [cleanupNotice]);

  useEffect(() => {
    if (!cleanupDone) return;
    const timer = window.setTimeout(() => { setCleanupDone(false); }, CLEANUP_DONE_MS);
    return () => window.clearTimeout(timer);
  }, [cleanupDone]);

  const reload = () => setStorageVersion((value) => value + 1);
  const reloadLocation = () => setLocationVersion((value) => value + 1);

  useEffect(() => {
    if (!available) return;
    let current = true;
    const endActivity = beginActivity(activityRef.current);
    const requestSeq = ++storageRequestSeq.current;
    const eventSeqAtStart = latestStorageEventSeq.current;
    setStorageError(false);
    void invoke<Storage>('records_storage_info').then(
      (value) => {
        if (!current || !value || requestSeq !== storageRequestSeq.current) return;
        const newerEvent = latestStorageEventSeq.current > eventSeqAtStart ? latestStorageEvent.current : null;
        const hydrated: Storage = { ...value, autoCleanupIntervalHours: value.autoCleanupIntervalHours ?? 1 };
        setStorage(newerEvent ? mergeStorageUpdate(hydrated, newerEvent) : hydrated);
        setStorageError(false);
      },
      () => { if (current && requestSeq === storageRequestSeq.current) setStorageError(true); },
    ).finally(endActivity);
    return () => { current = false; endActivity(); };
  }, [available, storageVersion]);

  useEffect(() => {
    if (!locationsAvailable) return;
    let current = true;
    const requestSeq = ++locationRequestSeq.current;
    setLocationError(false);
    void invoke<StorageLocationInfo>('storage_location_info').then(
      (value) => {
        if (!current || requestSeq !== locationRequestSeq.current) return;
        if (value) setLocation(value);
        setLocationError(false);
      },
      () => {
        if (current && requestSeq === locationRequestSeq.current) setLocationError(true);
      },
    );
    return () => { current = false; };
  }, [locationsAvailable, locationVersion]);

  useEffect(() => {
    if (!available) return;
    let disposed = false;
    let remove: (() => void) | undefined;
    void listen<StorageUpdatePayload>('records_storage_changed', ({ payload }) => {
      if (disposed) return;
      const update: StorageUpdate = typeof payload === 'number'
        ? { bytes: payload }
        : {
          bytes: payload.bytes,
          ...(payload.breakdown ? { breakdown: payload.breakdown } : {}),
          ...(payload.cacheBytes !== undefined ? { cacheBytes: payload.cacheBytes } : {}),
        };
      latestStorageEventSeq.current += 1;
      latestStorageEvent.current = update;
      setStorage((previous) => previous && mergeStorageUpdate(previous, update));
    }).then((unlisten) => { if (disposed) unlisten(); else remove = unlisten; }).catch(() => {});
    return () => { disposed = true; remove?.(); };
  }, [available]);

  function buildPolicy(overrides: Partial<{ limit: number; maxAgeDays: number; maxStorageMb: number; autoCleanupIntervalHours: number }>): Policy {
    const nextLimit = overrides.limit ?? currentLimit;
    const nextAge = overrides.maxAgeDays ?? currentAge;
    const nextStorageMb = overrides.maxStorageMb ?? (storage?.maxStorageMb ?? 0);
    const nextInterval = overrides.autoCleanupIntervalHours ?? currentInterval;
    return {
      limit: nextLimit,
      ...(nextAge > 0 ? { maxAgeDays: nextAge } : {}),
      ...(nextStorageMb > 0 ? { maxStorageMb: nextStorageMb } : {}),
      autoCleanupIntervalHours: nextInterval,
    };
  }

  async function perform(kind: CleanupBusyKind, action: () => Promise<void>) {
    if (pending.current || storageTasks.getSnapshot().cleanupBusy !== null) return;
    pending.current = true;
    storageTasks.setCleanupBusy(kind);
    storageTasks.setCleanupFeedback(undefined);
    const endActivity = beginActivity(activityRef.current);
    try { await action(); }
    catch (error) {
      const stale = errorCode(error) === 'clipboard_cleanup_changed';
      storageTasks.setCleanupFeedback({ message: stale ? 'clipboardCleanupChanged' : 'clipboardCleanupFailed', error: true });
      if (mounted.current && stale) reload();
    } finally {
      endActivity();
      pending.current = false;
      storageTasks.setCleanupBusy(null);
    }
  }

  function clearPolicyDrafts() {
    setLimitDraft(null);
    setAgeDraft(null);
    setStorageLimitDraft(null);
    setIntervalDraft(null);
    clearRestoredField();
  }

  function applyPolicyToStorage(policy: Policy) {
    setStorage((previous) => previous && {
      bytes: previous.bytes,
      ...(previous.breakdown ? { breakdown: previous.breakdown } : {}),
      ...(previous.cacheBytes !== undefined ? { cacheBytes: previous.cacheBytes } : {}),
      ...policy,
    });
    clearPolicyDrafts();
  }

  async function apply({ policy, token, sectionReset }: Preview & { policy: Policy | null; sectionReset?: boolean }, selected?: number, shouldClearCache = false) {
    let result: CleanupApplyResult | null = null;
    if (sectionReset) {
      await invoke('settings_section_reset', { section: 'storageRetention', cleanupToken: token });
    } else {
      result = await invoke<CleanupApplyResult>('records_cleanup_apply', {
        policy,
        token,
        ...(selected === undefined ? {} : { categories: selected }),
        ...(shouldClearCache ? { clearCache: true } : {}),
      });
    }
    if (result?.mediaCleanupFailed) {
      storageTasks.setCleanupFeedback({ message: 'clipboardCleanupMediaFailed', error: true });
    }
    if (!mounted.current) return;
    if (policy) {
      applyPolicyToStorage(policy);
    } else if (result) {
      const noticeText = formatManualCleanupMessage(result, locale, number, t);
      if (noticeText) {
        setCleanupNotice(noticeText);
        setCleanupDone(true);
      }
    }
    reload();
  }

  function buildMergedPolicy(): Policy | null {
    if (!available || !storage || cleanup || busy || retentionResetOpen || retentionResetBusy || hasInvalidDraft || !hasValidPolicyChange) return null;
    return buildPolicy({
      ...(canSaveLimit ? { limit: parsedLimit } : {}),
      ...(canSaveAge ? { maxAgeDays: parsedAge } : {}),
      ...(canSaveStorageMb ? { maxStorageMb: parsedStorageMb } : {}),
      ...(canSaveInterval ? { autoCleanupIntervalHours: parsedInterval } : {}),
    });
  }

  function preview(policy: Policy | null): Promise<'ok' | 'blocked'> {
    clearPolicyAutoSave();
    if (!available || cleanup || retentionResetOpen || retentionResetBusy) return Promise.resolve('ok');
    if (pending.current || storageTasks.getSnapshot().cleanupBusy !== null) return inFlightPolicy.current ?? Promise.resolve('ok');
    let outcome: 'ok' | 'blocked' = 'ok';
    if (!policy) {
      setCleanupNotice(null);
      setCleanupDone(false);
    }
    const task = perform(policy ? 'preview-policy' : 'preview-manual', async () => {
      const result = await invoke<Preview>('records_cleanup_preview', { policy });
      const candidate = { ...result, policy };
      if (policy && !candidate.count) {
        storageTasks.setCleanupBusy('apply');
        await apply(candidate);
      } else if (mounted.current) {
        setMask(0);
        setClearCache(false);
        setCleanup(candidate);
        if (policy) outcome = 'blocked';
      }
    }).then(() => outcome);
    if (policy) {
      inFlightPolicy.current = task;
      void task.finally(() => {
        if (inFlightPolicy.current === task) inFlightPolicy.current = null;
      });
    }
    return task;
  }

  async function handleResetRetentionClick() {
    if (!available || !storage || cleanup || busy || retentionResetOpen || retentionResetBusy || retentionResetPending.current) return;
    if (pending.current || storageTasks.getSnapshot().cleanupBusy !== null) return;
    clearPolicyAutoSave();
    setRetentionResetError(false);
    setQuitFieldError(false);
    const policyIsDefault = currentLimit === DEFAULT_HISTORY_POLICY.limit
      && currentAge === 0
      && currentStorageMb === 0
      && currentInterval === DEFAULT_HISTORY_POLICY.autoCleanupIntervalHours;
    if (policyIsDefault) {
      setRetentionResetOpen(true);
      return;
    }
    await perform('preview-policy', async () => {
      const result = await invoke<Preview>('records_cleanup_preview', { policy: DEFAULT_HISTORY_POLICY });
      if (!mounted.current) return;
      if (!result.count) {
        setRetentionResetOpen(true);
      } else {
        setMask(0);
        setClearCache(false);
        setCleanup({ ...result, policy: DEFAULT_HISTORY_POLICY, sectionReset: true });
      }
    });
  }

  function closeRetentionResetDialog() {
    if (retentionResetPending.current) return;
    setRetentionResetOpen(false);
    setRetentionResetError(false);
  }

  async function confirmRetentionResetDialog() {
    if (retentionResetPending.current) return;
    retentionResetPending.current = true;
    setRetentionResetBusy(true);
    setRetentionResetError(false);
    try {
      await invoke('settings_section_reset', { section: 'storageRetention' });
      if (!mounted.current) return;
      clearPolicyAutoSave();
      applyPolicyToStorage(DEFAULT_HISTORY_POLICY);
      setRetentionResetOpen(false);
      reload();
    } catch {
      if (mounted.current) setRetentionResetError(true);
    } finally {
      retentionResetPending.current = false;
      if (mounted.current) setRetentionResetBusy(false);
    }
  }

  const latestAutoSaveRef = useRef<() => void>(() => {});
  latestAutoSaveRef.current = () => {
    const nextPolicy = buildMergedPolicy();
    if (nextPolicy) void preview(nextPolicy);
  };

  useEffect(() => {
    if (draftRevision === 0) return;
    clearPolicyAutoSave();
    if (!available || !storage || cleanup || busy || retentionResetOpen || retentionResetBusy || hasInvalidDraft || !hasValidPolicyChange) return;
    policyAutoSaveTimer.current = window.setTimeout(() => {
      policyAutoSaveTimer.current = null;
      latestAutoSaveRef.current();
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
    return clearPolicyAutoSave;
    // Intentionally schedule only when user edits a draft so failed saves never loop.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [draftRevision]);

  useEffect(() => () => {
    clearPolicyAutoSave();
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
  }, []);

  const policyFlushRef = useRef<() => 'ok' | 'blocked' | Promise<'ok' | 'blocked'>>(() => 'ok');
  policyFlushRef.current = () => {
    clearPolicyAutoSave();
    if (inFlightPolicy.current) return inFlightPolicy.current;
    const nextPolicy = buildMergedPolicy();
    if (!nextPolicy) return 'ok';
    return preview(nextPolicy);
  };
  useEffect(() => registerSettingsFlush(() => policyFlushRef.current()), []);

  function close() {
    if (pending.current) return;
    clearPolicyAutoSave();
    const hadPolicy = Boolean(cleanup?.policy);
    if (hadPolicy && !cleanup?.sectionReset) {
      clearPolicyDrafts();
    }
    setClearCache(false);
    setCleanup(undefined);
    if (!hadPolicy && hasValidPolicyChange && !hasInvalidDraft) {
      setDraftRevision((v) => v + 1);
    }
  }

  function confirm() {
    if (!cleanup || (!cleanup.policy && !mask && !clearCache)) return;
    const hadPolicy = Boolean(cleanup.policy);
    void perform('apply', async () => {
      try { await apply(cleanup, cleanup.policy ? undefined : mask, cleanup.policy ? false : clearCache); }
      finally {
        if (mounted.current) {
          setClearCache(false);
          setCleanup(undefined);
          if (!hadPolicy && hasValidPolicyChange && !hasInvalidDraft) {
            setDraftRevision((v) => v + 1);
          }
        }
      }
    });
  }

  async function handleOpenDataDir() {
    if (!locationsAvailable || storageTasks.getSnapshot().locationBusy !== null) return;
    storageTasks.setLocationBusy('openData');
    storageTasks.setLocationFeedback(undefined);
    try {
      await invoke('storage_open_data_dir');
    } catch {
      storageTasks.setLocationFeedback({ key: 'storageOpenDirFailed', error: true });
    } finally {
      storageTasks.setLocationBusy(null);
    }
  }

  async function handleChangeDataDir() {
    if (!locationsWritable || storageTasks.getSnapshot().locationBusy !== null) return;
    storageTasks.setLocationBusy('changeData');
    storageTasks.setLocationFeedback(undefined);
    activity?.(1);
    try {
      const updated = await invoke<StorageLocationInfo | null>('storage_data_dir_pick');
      if (updated) {
        storageTasks.setLocationFeedback({ key: 'storageDirMigrated' });
        if (mounted.current) {
          setLocation(updated);
          setLocationError(false);
          reload();
        }
      }
    } catch (error) {
      storageTasks.setLocationFeedback({ key: migrationErrorKey(error), error: true });
    } finally {
      activity?.(-1);
      storageTasks.setLocationBusy(null);
    }
  }

  async function handleResetDataDir() {
    if (!locationsWritable || !location?.isCustomDataDir || storageTasks.getSnapshot().locationBusy !== null) return;
    storageTasks.setLocationBusy('resetData');
    storageTasks.setLocationFeedback(undefined);
    activity?.(1);
    try {
      const updated = await invoke<StorageLocationInfo>('storage_data_dir_reset');
      storageTasks.setLocationFeedback({ key: 'storageDirResetDone' });
      if (mounted.current) {
        setLocation(updated);
        setLocationError(false);
        reload();
      }
    } catch (error) {
      storageTasks.setLocationFeedback({ key: migrationErrorKey(error), error: true });
    } finally {
      activity?.(-1);
      storageTasks.setLocationBusy(null);
    }
  }

  async function handleOpenLogDir() {
    if (!locationsAvailable || storageTasks.getSnapshot().locationBusy !== null) return;
    storageTasks.setLocationBusy('openLog');
    storageTasks.setLocationFeedback(undefined);
    try {
      await invoke('storage_open_log_dir');
    } catch {
      storageTasks.setLocationFeedback({ key: 'storageOpenDirFailed', error: true });
    } finally {
      storageTasks.setLocationBusy(null);
    }
  }

  function stepPolicyInput(
    event: KeyboardEvent<HTMLInputElement>,
    field: PolicyField,
    valid: boolean,
    parsed: number,
    current: number,
    max: number,
    setDraft: (value: string | null) => void,
  ) {
    if (event.key === 'Escape' && !busy) {
      clearPolicyAutoSave();
      setDraft(null);
      clearRestoredField(field);
      setDraftRevision((v) => v + 1);
      return;
    }
    if (
      !busy
      && (event.key === 'ArrowUp' || event.key === 'ArrowDown')
      && !event.shiftKey
      && !event.altKey
      && !event.ctrlKey
      && !event.metaKey
    ) {
      event.preventDefault();
      const base = valid ? parsed : current;
      const next = Math.min(max, Math.max(0, base + (event.key === 'ArrowUp' ? 1 : -1)));
      setDraft(String(next));
      clearRestoredField(field);
      setDraftRevision((v) => v + 1);
    }
  }

  function formatCount(count: number) {
    return count === 1 ? t('storageItemCountOne') : t('storageItemCount').replace('{count}', number.format(count));
  }

  function submitPolicyForm() {
    clearPolicyAutoSave();
    const next = buildMergedPolicy();
    if (next) preview(next);
  }

  async function changeQuitBehavior(
    field: 'clearOnQuit' | 'clearSystemClipboard',
    enabled: boolean,
  ) {
    if (quitFieldPending.current) return;
    if (field === 'clearOnQuit' && (!available || enabled === clearOnQuit)) return;
    if (field === 'clearSystemClipboard' && (!clearSystemClipboardAvailable || enabled === clearSystemClipboardOnHistoryClear)) return;
    quitFieldPending.current = true;
    setSavingQuitField(field);
    setQuitFieldError(false);
    try {
      await invoke(
        'clipboard_behavior_set',
        field === 'clearOnQuit'
          ? { clearOnQuit: enabled }
          : { clearSystemClipboardOnHistoryClear: enabled },
      );
    } catch {
      if (mounted.current) setQuitFieldError(true);
    } finally {
      quitFieldPending.current = false;
      if (mounted.current) setSavingQuitField(null);
    }
  }

  function makePolicyProps(
    field: PolicyField,
    max: number,
    draft: string | null,
    setDraft: (value: string | null) => void,
    valid: boolean,
    invalid: boolean,
    parsed: number,
    current: number,
  ) {
    return {
      max,
      available: available && Boolean(storage),
      busy,
      current,
      draft,
      valid,
      invalid,
      parsed,
      restored: restoredField === field,
      number,
      t,
      onSubmit: submitPolicyForm,
      onFocus: () => clearRestoredField(field),
      onChange: (value: string) => { setDraft(value); clearRestoredField(field); setDraftRevision((v) => v + 1); },
      onRestore: () => { setDraft(null); setDraftRevision((v) => v + 1); showRestoredField(field); },
      onClear: () => { setDraft(null); setDraftRevision((v) => v + 1); },
      onStep: (event: KeyboardEvent<HTMLInputElement>) => stepPolicyInput(event, field, valid, parsed, current, max, setDraft),
    };
  }

  const renderRetentionCheckbox = (
    settingKey: string,
    slug: string,
    label: string,
    field: 'clearOnQuit' | 'clearSystemClipboard',
    checked: boolean,
    fieldAvailable: boolean,
  ) => (
    <div className="settings-search-row" data-setting-key={settingKey}>
      <SettingsField
        label={label}
        labelId={`${id}-${slug}-label`}
        t={t}
      >
        {fieldAvailable
          ? <input
              id={`${id}-${slug}`}
              type="checkbox"
              className="settings-checkbox clipboard-behavior-checkbox"
              aria-labelledby={`${id}-${slug}-label`}
              checked={checked}
              aria-disabled={savingQuitField === field || undefined}
              onChange={(event) => { if (!quitFieldPending.current) void changeQuitBehavior(field, event.target.checked); }}
            />
          : <span className="settings-badge">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</span>}
      </SettingsField>
    </div>
  );

  let cleanupDialogTitle = '';
  let cleanupDialogDescription: string | undefined;
  let cleanupConfirmLabel = '';
  if (cleanup) {
    const countText = number.format(cleanup.count);
    if (cleanup.sectionReset) {
      cleanupDialogTitle = t('settingsResetSectionTitle').replace('{section}', t('clipboardHistoryStorage'));
      cleanupDialogDescription = t(
        cleanup.count === 1 ? 'settingsResetSectionCleanupDescriptionOne' : 'settingsResetSectionCleanupDescription',
      ).replace('{count}', countText);
      cleanupConfirmLabel = t('settingsResetConfirm');
    } else if (cleanup.policy) {
      cleanupDialogTitle = t('clipboardHistoryPolicyHeading');
      cleanupDialogDescription = t(
        cleanup.count === 1 ? 'clipboardCleanupMessageOne' : 'clipboardCleanupMessage',
      ).replace('{count}', countText);
      cleanupConfirmLabel = t('clipboardCleanupApply');
    } else {
      cleanupDialogTitle = t('clipboardManualCleanup');
      cleanupConfirmLabel = t('clipboardCleanupClear');
    }
  }

  return <div className="settings-sections">
    <section aria-labelledby="clipboard-storage-usage-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-storage-usage-heading">{t('storageUsageHeading')}</h2>
        <button ref={manualCleanupButton} type="button" className="settings-action clipboard-clear-records" aria-haspopup="dialog" disabled={!available} aria-disabled={busy || undefined}
          onMouseDown={() => {
            clickingManualCleanup.current = true;
            requestAnimationFrame(() => { clickingManualCleanup.current = false; });
          }}
          onClick={(event) => { clickingManualCleanup.current = false; event.currentTarget.focus({ preventScroll: true }); preview(null); }}>
          {cleanupDone && <Check className="settings-action-done-icon" aria-hidden="true" />}
          <span>{t('clipboardManualCleanup')}</span>
        </button>
      </div>
      <div className="settings-group">
        <div className="storage-usage-overview" data-setting-key="storage.usage">
          <div className="storage-usage-header">
            <div className="settings-shortcut-name">
              <span className="settings-field-content">{t('clipboardStorageUsed')}</span>
              <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardStorageUsed'))} text={storageHelp} />
            </div>
            <span className="storage-usage-total" aria-live="polite">{storageUnavailable || storageError ? t('clipboardStorageUnavailable') : storage ? storageSize(storage.bytes, locale) : '—'}</span>
          </div>
          <div className="storage-usage-bar" aria-hidden="true">
            {breakdownTotal > 0 && breakdown && breakdownKinds.map(({ key }) => {
              const bytes = breakdown[key].bytes;
              if (!bytes) return null;
              return <span key={key} className="storage-usage-segment" data-kind={key} style={{ width: `${(bytes / breakdownTotal) * 100}%` }} />;
            })}
            {breakdownTotal > 0 && cacheBytes > 0 && <span key="cache" className="storage-usage-segment" data-kind="cache" style={{ width: `${(cacheBytes / breakdownTotal) * 100}%` }} />}
          </div>
        </div>
        {breakdownKinds.map(({ key, label }) => {
          const usage = breakdown?.[key];
          return <div className="settings-field storage-usage-row" key={key} data-storage-kind={key}>
            <span className="storage-usage-dot" data-kind={key} aria-hidden="true" />
            <span className="settings-field-content">{t(label)}</span>
            <div className="storage-usage-meta">
              <span className="storage-usage-count">{usage ? formatCount(usage.count) : '—'}</span>
              <span className="storage-usage-size">{usage ? storageSize(usage.bytes, locale) : '—'}</span>
            </div>
          </div>;
        })}
        <div className="settings-field storage-usage-row" data-storage-kind="cache">
          <span className="storage-usage-dot" data-kind="cache" aria-hidden="true" />
          <span className="settings-field-content">{t('storageCache')}</span>
          <div className="storage-usage-meta">
            <span className="storage-usage-size">{storage ? storageSize(cacheBytes, locale) : '—'}</span>
          </div>
        </div>
        {available && storageError && !storageUnavailable && <div className="settings-field" role="alert">
          <span className="settings-field-content settings-error">{t('nativeError')}</span>
          <button type="button" className="settings-action" onClick={reload}>{t('retry')}</button>
        </div>}
        {cleanupNotice && <p className="settings-field-note storage-cleanup-status" role="status">{cleanupNotice}</p>}
      </div>
    </section>

    <section aria-labelledby="clipboard-storage-heading">
      <div className="settings-section-heading">
        <h2 id="clipboard-storage-heading">{t('clipboardHistoryStorage')}</h2>
        <button
          ref={resetRetentionButton}
          type="button"
          className="settings-action settings-section-reset"
          aria-haspopup="dialog"
          disabled={!available || !storage || isDefaultRetention}
          aria-disabled={busy || retentionResetBusy || undefined}
          onMouseDown={() => {
            clickingResetRetention.current = true;
            requestAnimationFrame(() => { clickingResetRetention.current = false; });
          }}
          onClick={(event) => {
            clickingResetRetention.current = false;
            event.currentTarget.focus({ preventScroll: true });
            void handleResetRetentionClick();
          }}
        >
          {t('settingsResetSection')}
        </button>
      </div>
      <div className="settings-group" onBlur={(event) => {
        if (!available || !storage || cleanup || busy || retentionResetOpen || retentionResetBusy) return;
        const next = event.relatedTarget as Node | null;
        if (
          clickingManualCleanup.current
          || clickingResetRetention.current
          || (next && (
            event.currentTarget.contains(next)
            || next === manualCleanupButton.current
            || next === resetRetentionButton.current
          ))
        ) return;
        const nextPolicy = buildMergedPolicy();
        if (nextPolicy) preview(nextPolicy);
      }}>
        <PolicyNumberField
          settingKey="storage.retentionPeriod"
          inputId={`${id}-retention`}
          noteId={`${id}-retention-note`}
          label={t('clipboardHistoryAge')}
          help={t('clipboardHistoryAgeHelp')}
          unit={t('storageUnitDays')}
          maxLength={4}
          {...makePolicyProps('age', 3650, ageDraft, setAgeDraft, ageValid, ageInvalid, parsedAge, currentAge)}
        />
        <PolicyNumberField
          settingKey="storage.historyLimit"
          inputId={`${id}-limit`}
          noteId={`${id}-limit-note`}
          label={t('clipboardHistoryLimit')}
          help={t('clipboardHistoryLimitHelp')}
          unit={t('storageUnitItems')}
          maxLength={7}
          {...makePolicyProps('limit', 1_000_000, limitDraft, setLimitDraft, limitValid, limitInvalid, parsedLimit, currentLimit)}
        />
        <PolicyNumberField
          settingKey="storage.storageLimit"
          inputId={`${id}-storage-limit`}
          noteId={`${id}-storage-limit-note`}
          label={t('clipboardStorageLimit')}
          help={t('clipboardStorageLimitHelp')}
          unit={t('storageUnitMb')}
          maxLength={6}
          {...makePolicyProps('storageLimit', MAX_STORAGE_MB, storageLimitDraft, setStorageLimitDraft, storageMbValid, storageMbInvalid, parsedStorageMb, currentStorageMb)}
        />
        <PolicyNumberField
          settingKey="storage.cleanupInterval"
          inputId={`${id}-cleanup-interval`}
          noteId={`${id}-cleanup-interval-note`}
          label={t('storageAutoCleanupInterval')}
          help={t('storageAutoCleanupIntervalHelp')}
          unit={t('storageUnitHours')}
          maxLength={3}
          {...makePolicyProps('interval', 720, intervalDraft, setIntervalDraft, intervalValid, intervalInvalid, parsedInterval, currentInterval)}
        />
        {renderRetentionCheckbox('storage.clearOnQuit', 'clear-on-quit', t('clipboardClearOnQuit'), 'clearOnQuit', clearOnQuit, available)}
        {renderRetentionCheckbox('storage.clearSystemClipboard', 'clear-system-clipboard', t('clipboardClearSystemClipboard'), 'clearSystemClipboard', clearSystemClipboardOnHistoryClear, clearSystemClipboardAvailable)}
        {quitFieldError && <p className="settings-field-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
        {feedback && <p className="settings-field-note" role={feedback.error ? 'alert' : 'status'}>{t(feedback.message)}</p>}
      </div>
    </section>

    <div className="settings-search-row" data-setting-key="storage.backup">
      <BackupSettings t={t} available={backupAvailable} storageUnavailable={storageUnavailable} activity={activity} onImported={reload} />
    </div>

    <section aria-labelledby="storage-location-heading">
      <div className="settings-section-heading">
        <h2 id="storage-location-heading">{t('storageLocationHeading')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-field storage-location-item" data-setting-key="storage.dataDir">
          <div className="settings-field-main">
            <div className="settings-field-label-row settings-shortcut-name">
              <span className="settings-field-content">{t('storageDataDir')}</span>
              <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('storageDataDir'))} text={t('storageDataDirHelp')} />
            </div>
            <p className="settings-field-subtitle">{t('storageDataDirSubtitle')}</p>
          </div>
          <div className="storage-location-detail">
            <p className="storage-location-path" title={location?.dataDir ?? undefined}>{location?.dataDir ?? '—'}</p>
            <div className="storage-location-actions">
              <button type="button" className="settings-action clipboard-icon-button" title={t('storageOpenFolder')}
                aria-label={t('storageOpenFolder')} disabled={!locationsAvailable || locationBusy !== null}
                onClick={() => void handleOpenDataDir()}><FolderOpen aria-hidden="true" /></button>
              <button type="button" className="settings-action clipboard-icon-button" title={t('storageChangeFolder')}
                aria-label={t('storageChangeFolder')} disabled={!locationsWritable || locationBusy !== null}
                onClick={() => void handleChangeDataDir()}><FolderSync aria-hidden="true" /></button>
              <button type="button" className="settings-action clipboard-icon-button" title={t('storageResetFolder')}
                aria-label={t('storageResetFolder')} disabled={!locationsWritable || !location?.isCustomDataDir || locationBusy !== null}
                onClick={() => void handleResetDataDir()}><RotateCcw aria-hidden="true" /></button>
            </div>
          </div>
        </div>
        <div className="settings-field storage-location-item" data-setting-key="storage.logDir">
          <div className="settings-field-main">
            <div className="settings-field-label-row">
              <span className="settings-field-content">{t('storageLogDir')}</span>
            </div>
            <p className="settings-field-subtitle">{t('storageLogDirDescription')}</p>
          </div>
          <div className="storage-location-detail">
            <p className="storage-location-path" title={location?.logDir ?? undefined}>{location?.logDir ?? '—'}</p>
            <div className="storage-location-actions">
              <button type="button" className="settings-action clipboard-icon-button" title={t('storageOpenLogFolder')}
                aria-label={t('storageOpenLogFolder')} disabled={!locationsAvailable || locationBusy !== null}
                onClick={() => void handleOpenLogDir()}><FolderOpen aria-hidden="true" /></button>
            </div>
          </div>
        </div>
        {locationError && <div className="settings-field" role="alert">
          <span className="settings-field-content settings-error">{t('nativeError')}</span>
          <button type="button" className="settings-action" onClick={reloadLocation}>{t('retry')}</button>
        </div>}
        {locationFeedback && <p className={`settings-field-note${locationFeedback.error ? '' : ' storage-location-status'}`}
          role={locationFeedback.error ? 'alert' : 'status'}>{t(locationFeedback.key)}</p>}
      </div>
    </section>

    {retentionResetOpen && <SectionResetConfirmDialog
      t={t}
      title={t('settingsResetSectionTitle').replace('{section}', t('clipboardHistoryStorage'))}
      description={t('settingsResetSectionDescription')}
      loading={retentionResetBusy}
      error={retentionResetError}
      onCancel={closeRetentionResetDialog}
      onConfirm={() => void confirmRetentionResetDialog()}
    />}

    {cleanup && <SettingsDialog role="alertdialog" className="settings-cleanup-dialog" loading={busy} loadingLabel={t('working')}
      title={cleanupDialogTitle} description={cleanupDialogDescription}
      onClose={close} onConfirm={confirm}>
      <form onSubmit={(event) => { event.preventDefault(); confirm(); }}>
        {cleanup.categories && <fieldset className="clipboard-cleanup-categories" aria-label={t('clipboardCleanupCategories')} disabled={busy}>
          {cleanup.categories.map((count, index) => <label className="clipboard-cleanup-category" key={categories[index]}>
            <input type="checkbox" className="settings-check" checked={Boolean(mask & (1 << index))} disabled={!count}
              onChange={(event) => { event.currentTarget.focus({ preventScroll: true }); setMask((current) => current ^ (1 << index)); }} />
            <span>{t(categories[index])}</span><span className="clipboard-cleanup-count">{number.format(count)}</span>
          </label>)}
          <label className="clipboard-cleanup-category" key="cache">
            <input type="checkbox" className="settings-check" checked={clearCache} disabled={!cleanup.cacheBytes}
              onChange={(event) => { event.currentTarget.focus({ preventScroll: true }); setClearCache(event.target.checked); }} />
            <span>{t('storageCache')}</span><span className="clipboard-cleanup-count">{storageSize(cleanup.cacheBytes ?? 0, locale)}</span>
          </label>
        </fieldset>}
        <div className="settings-dialog-actions">
          <button type="button" data-dialog-action="cancel" className="settings-action" aria-keyshortcuts="Escape" aria-disabled={busy || undefined} onClick={close}>
            {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
          </button>
          <button type="submit" data-initial-focus={cleanup.policy ? true : undefined} className="settings-action clipboard-confirm-action" aria-keyshortcuts="Enter" disabled={!cleanup.policy && !mask && !clearCache} aria-disabled={busy || undefined}>
            {cleanupConfirmLabel}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
          </button>
        </div>
      </form>
    </SettingsDialog>}
  </div>;
}
