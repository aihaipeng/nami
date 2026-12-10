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
import type { MessageKey, Translate } from '../shared/i18n';
import {
  SETTINGS_AUTO_SAVE_DELAY_MS,
  parseNumberInRange,
  registerSettingsFlush,
} from './autoSave';
import { BackupSettings } from './BackupSettings';
import { SettingsDialog } from './SettingsDialog';
import { useSettingsToast } from './SettingsToast';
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
  const bytes = result.reclaimedBytes ?? 0;
  const reclaimed = storageSize(bytes, locale);
  if (result.removed > 0 && result.cacheCleared) {
    const key = result.removed === 1 ? 'storageManualCleanedOneWithCache' : 'storageManualCleanedWithCache';
    return t(key).replace('{count}', number.format(result.removed)).replace('{size}', reclaimed);
  }
  if (result.removed > 0) {
    if (bytes <= 0) {
      const key = result.removed === 1 ? 'storageManualCleanedOneNoBytes' : 'storageManualCleanedNoBytes';
      return t(key).replace('{count}', number.format(result.removed));
    }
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
const CLEANUP_DONE_MS = 1800;
const MAX_STORAGE_MB = 100_000;
const DEFAULT_HISTORY_POLICY: Policy = { limit: 500, autoCleanupIntervalHours: 1 };

function PolicyNumberField({
  settingKey,
  inputId,
  label,
  help,
  unit,
  maxLength,
  available,
  busy,
  current,
  draft,
  valid,
  invalid,
  parsed,
  onSubmit,
  onChange,
  onRestore,
  onClear,
  onStep,
}: {
  settingKey: string;
  inputId: string;
  label: string;
  help: string;
  unit: string;
  maxLength: number;
  available: boolean;
  busy: boolean;
  current: number;
  draft: string | null;
  valid: boolean;
  invalid: boolean;
  parsed: number;
  onSubmit: () => void;
  onChange: (value: string) => void;
  onRestore: () => void;
  onClear: () => void;
  onStep: (event: KeyboardEvent<HTMLInputElement>) => void;
}) {
  return <div className="settings-search-row" data-setting-key={settingKey}>
    <form noValidate className="settings-field" onSubmit={(event) => { event.preventDefault(); onSubmit(); }}>
      <div className="settings-field-main">
        <label className="settings-field-content" htmlFor={inputId}>{label}</label>
        <p className="settings-field-subtitle">{help}</p>
      </div>
      {available ? <div className="settings-history-limit">
        <input id={inputId} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={maxLength} className="settings-text-input"
          value={draft ?? String(current)} readOnly={busy} aria-invalid={invalid || undefined}
          aria-description={help}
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
  locale,
  activity,
}: HistoryStorageSettingsProps) {
  const toast = useSettingsToast();
  const id = useId();
  const storageTasks = useStorageTaskStore();
  const taskState = useStorageTaskSnapshot(storageTasks);
  const locationBusy = taskState.locationBusy;
  const busy = taskState.cleanupBusy !== null;
  const heavyBusy = storageTasks.hasHeavyTask();
  const [storage, setStorage] = useState<Storage>();
  const [storageError, setStorageError] = useState(false);
  const [location, setLocation] = useState<StorageLocationInfo>();
  const [locationError, setLocationError] = useState(false);
  const [cleanupDone, setCleanupDone] = useState(false);
  const [storageVersion, setStorageVersion] = useState(0);
  const [locationVersion, setLocationVersion] = useState(0);
  const [limitDraft, setLimitDraft] = useState<string | null>(null);
  const [ageDraft, setAgeDraft] = useState<string | null>(null);
  const [storageLimitDraft, setStorageLimitDraft] = useState<string | null>(null);
  const [intervalDraft, setIntervalDraft] = useState<string | null>(null);
  const [draftRevision, setDraftRevision] = useState(0);
  const [cleanup, setCleanup] = useState<(Preview & { policy: Policy | null; resetSection?: 'storageRetention' })>();
  const [resetDirConfirmOpen, setResetDirConfirmOpen] = useState(false);
  const [mask, setMask] = useState(0);
  const [clearCache, setClearCache] = useState(false);
  const pending = useRef(false);
  const mounted = useRef(false);
  const storageRequestSeq = useRef(0);
  const locationRequestSeq = useRef(0);
  const latestStorageEventSeq = useRef(0);
  const latestStorageEvent = useRef<StorageUpdate | null>(null);
  const policyAutoSaveTimer = useRef<number | null>(null);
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
  const savedRetentionIsDefault = currentLimit === DEFAULT_HISTORY_POLICY.limit
    && currentAge === 0
    && currentStorageMb === 0
    && currentInterval === DEFAULT_HISTORY_POLICY.autoCleanupIntervalHours;
  const isDefaultRetention = savedRetentionIsDefault && !hasInvalidDraft && !hasValidPolicyChange;

  function clearPolicyAutoSave() {
    if (policyAutoSaveTimer.current !== null) {
      window.clearTimeout(policyAutoSaveTimer.current);
      policyAutoSaveTimer.current = null;
    }
  }

  const number = new Intl.NumberFormat(locale);
  const storageHelp = t('clipboardStorageUsedHelp');
  const breakdown = storage?.breakdown;
  const cacheBytes = storage?.cacheBytes ?? 0;
  const breakdownTotal = breakdown ? breakdown.text.bytes + breakdown.image.bytes + breakdown.files.bytes + cacheBytes : 0;
  const breakdownCountTotal = breakdown ? breakdown.text.count + breakdown.image.count + breakdown.files.count : 0;
  const nothingToClean = Boolean(storage && storage.bytes === 0 && breakdownTotal === 0 && breakdownCountTotal === 0 && cacheBytes === 0);
  const restoredFieldOnBlur = useRef<'age' | 'limit' | 'storage' | 'interval' | null>(null);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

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

  async function perform(kind: CleanupBusyKind, action: () => Promise<void>, rollbackDraftsOnError = false) {
    if (pending.current || storageTasks.hasHeavyTask()) return;
    pending.current = true;
    storageTasks.setCleanupBusy(kind);
    const endActivity = beginActivity(activityRef.current);
    try { await action(); }
    catch (error) {
      const stale = errorCode(error) === 'clipboard_cleanup_changed';
      toast.error(t(stale ? 'clipboardCleanupChanged' : 'clipboardCleanupFailed'));
      if (mounted.current) {
        if (rollbackDraftsOnError) clearPolicyDrafts();
        if (stale) reload();
      }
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

  async function apply(
    { policy, token, resetSection }: Preview & { policy: Policy | null; resetSection?: 'storageRetention' },
    selected?: number,
    shouldClearCache = false,
  ) {
    if (resetSection === 'storageRetention') {
      await invoke('settings_section_reset', {
        section: 'storageRetention',
        cleanupToken: token,
      });
      toast.success(t('clipboardRetentionUpdated'));
      if (!mounted.current) return;
      clearPolicyAutoSave();
      applyPolicyToStorage(DEFAULT_HISTORY_POLICY);
      reload();
      return;
    }
    const result = await invoke<CleanupApplyResult>('records_cleanup_apply', {
      policy,
      token,
      ...(selected === undefined ? {} : { categories: selected }),
      ...(shouldClearCache ? { clearCache: true } : {}),
    });
    if (result?.mediaCleanupFailed) {
      toast.error(t('clipboardCleanupMediaFailed'));
    }
    if (result) {
      if (!policy) {
        const noticeText = formatManualCleanupMessage(result, locale, number, t);
        if (noticeText) {
          toast.success(noticeText);
          if (mounted.current) setCleanupDone(true);
        }
      } else if (result.removed > 0) {
        const noticeText = formatManualCleanupMessage(result, locale, number, t);
        toast.success(noticeText ?? t('clipboardRetentionUpdated'));
      }
    }
    if (!mounted.current) return;
    if (policy) {
      applyPolicyToStorage(policy);
    }
    reload();
  }

  function buildMergedPolicy(ignoreInvalidField?: 'age' | 'limit' | 'storage' | 'interval' | null): Policy | null {
    if (!available || !storage || cleanup || busy) return null;
    const effectiveAgeInvalid = ignoreInvalidField !== 'age' && ageInvalid;
    const effectiveLimitInvalid = ignoreInvalidField !== 'limit' && limitInvalid;
    const effectiveStorageInvalid = ignoreInvalidField !== 'storage' && storageMbInvalid;
    const effectiveIntervalInvalid = ignoreInvalidField !== 'interval' && intervalInvalid;
    if (effectiveAgeInvalid || effectiveLimitInvalid || effectiveStorageInvalid || effectiveIntervalInvalid) return null;
    const effectiveCanSaveLimit = ignoreInvalidField !== 'limit' && canSaveLimit;
    const effectiveCanSaveAge = ignoreInvalidField !== 'age' && canSaveAge;
    const effectiveCanSaveStorage = ignoreInvalidField !== 'storage' && canSaveStorageMb;
    const effectiveCanSaveInterval = ignoreInvalidField !== 'interval' && canSaveInterval;
    if (!effectiveCanSaveLimit && !effectiveCanSaveAge && !effectiveCanSaveStorage && !effectiveCanSaveInterval) return null;
    return buildPolicy({
      ...(effectiveCanSaveLimit ? { limit: parsedLimit } : {}),
      ...(effectiveCanSaveAge ? { maxAgeDays: parsedAge } : {}),
      ...(effectiveCanSaveStorage ? { maxStorageMb: parsedStorageMb } : {}),
      ...(effectiveCanSaveInterval ? { autoCleanupIntervalHours: parsedInterval } : {}),
    });
  }

  function preview(policy: Policy | null): Promise<'ok' | 'blocked'> {
    clearPolicyAutoSave();
    if (!available || cleanup) return Promise.resolve('ok');
    if (pending.current || storageTasks.hasHeavyTask()) return inFlightPolicy.current ?? Promise.resolve('ok');
    let outcome: 'ok' | 'blocked' = 'ok';
    if (!policy) {
      setCleanupDone(false);
      clearPolicyDrafts();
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
    }, Boolean(policy)).then(() => outcome);
    if (policy) {
      inFlightPolicy.current = task;
      void task.finally(() => {
        if (inFlightPolicy.current === task) inFlightPolicy.current = null;
      });
    }
    return task;
  }

  async function handleResetRetentionClick() {
    if (!available || !storage || cleanup || busy) return;
    if (pending.current || storageTasks.hasHeavyTask()) return;
    clearPolicyAutoSave();
    clearPolicyDrafts();
    if (savedRetentionIsDefault) return;
    await perform('preview-policy', async () => {
      const result = await invoke<Preview>('records_cleanup_preview', { policy: DEFAULT_HISTORY_POLICY });
      if (result.count > 0) {
        if (mounted.current) {
          setMask(0);
          setClearCache(false);
          setCleanup({ ...result, policy: DEFAULT_HISTORY_POLICY, resetSection: 'storageRetention' });
        }
        return;
      }
      storageTasks.setCleanupBusy('apply');
      await invoke('settings_section_reset', { section: 'storageRetention' });
      toast.success(t('clipboardRetentionUpdated'));
      if (!mounted.current) return;
      clearPolicyAutoSave();
      applyPolicyToStorage(DEFAULT_HISTORY_POLICY);
      reload();
    });
  }

  const latestAutoSaveRef = useRef<() => void>(() => {});
  latestAutoSaveRef.current = () => {
    const nextPolicy = buildMergedPolicy();
    if (nextPolicy) void preview(nextPolicy);
  };

  useEffect(() => {
    if (draftRevision === 0) return;
    clearPolicyAutoSave();
    if (!available || !storage || cleanup || busy || hasInvalidDraft || !hasValidPolicyChange) return;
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
    if (cleanup?.policy) {
      clearPolicyDrafts();
    }
    setClearCache(false);
    setCleanup(undefined);
  }

  function confirm() {
    if (!cleanup || (!cleanup.policy && !mask && !clearCache)) return;
    void perform('apply', async () => {
      try { await apply(cleanup, cleanup.policy ? undefined : mask, cleanup.policy ? false : clearCache); }
      finally {
        if (mounted.current) {
          setClearCache(false);
          setCleanup(undefined);
        }
      }
    }, Boolean(cleanup.policy));
  }

  async function openDirectory(busyKind: 'openData' | 'openLog', commandName: 'storage_open_data_dir' | 'storage_open_log_dir') {
    if (!locationsAvailable || storageTasks.getSnapshot().locationBusy !== null) return;
    storageTasks.setLocationBusy(busyKind);
    try {
      await invoke(commandName);
    } catch {
      if (mounted.current) toast.error(t('storageOpenDirFailed'));
    } finally {
      storageTasks.setLocationBusy(null);
    }
  }

  async function handleChangeDataDir() {
    if (!locationsWritable || storageTasks.getSnapshot().locationBusy !== null || storageTasks.hasHeavyTask()) return;
    storageTasks.setLocationBusy('changeData');
    activity?.(1);
    try {
      const updated = await invoke<StorageLocationInfo | null>('storage_data_dir_pick');
      if (updated) {
        toast.success(t('storageDirMigrated'));
        if (mounted.current) {
          setLocation(updated);
          setLocationError(false);
          reload();
        }
      }
    } catch (error) {
      toast.error(t(migrationErrorKey(error)));
    } finally {
      activity?.(-1);
      storageTasks.setLocationBusy(null);
    }
  }

  function handleResetDataDir() {
    if (!locationsWritable || !location?.isCustomDataDir || storageTasks.getSnapshot().locationBusy !== null || storageTasks.hasHeavyTask()) return;
    setResetDirConfirmOpen(true);
  }

  async function executeResetDataDir() {
    if (!locationsWritable || !location?.isCustomDataDir || storageTasks.getSnapshot().locationBusy !== null || storageTasks.hasHeavyTask()) return;
    storageTasks.setLocationBusy('resetData');
    activity?.(1);
    try {
      const updated = await invoke<StorageLocationInfo>('storage_data_dir_reset');
      toast.success(t('storageDirResetDone'));
      if (mounted.current) {
        setResetDirConfirmOpen(false);
        setLocation(updated);
        setLocationError(false);
        reload();
      }
    } catch (error) {
      toast.error(t(migrationErrorKey(error)));
      if (mounted.current) setResetDirConfirmOpen(false);
    } finally {
      activity?.(-1);
      storageTasks.setLocationBusy(null);
    }
  }

  function stepPolicyInput(
    event: KeyboardEvent<HTMLInputElement>,
    valid: boolean,
    parsed: number,
    current: number,
    max: number,
    setDraft: (value: string | null) => void,
  ) {
    if (event.key === 'Escape' && !busy) {
      clearPolicyAutoSave();
      setDraft(null);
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

  function makePolicyProps(
    fieldKey: 'age' | 'limit' | 'storage' | 'interval',
    max: number,
    draft: string | null,
    setDraft: (value: string | null) => void,
    valid: boolean,
    invalid: boolean,
    parsed: number,
    current: number,
  ) {
    return {
      available: available && Boolean(storage),
      busy: busy || heavyBusy,
      current,
      draft,
      valid,
      invalid,
      parsed,
      onSubmit: submitPolicyForm,
      onChange: (value: string) => { setDraft(value); setDraftRevision((v) => v + 1); },
      onRestore: () => {
        restoredFieldOnBlur.current = fieldKey;
        setDraft(null);
        setDraftRevision((v) => v + 1);
      },
      onClear: () => { setDraft(null); setDraftRevision((v) => v + 1); },
      onStep: (event: KeyboardEvent<HTMLInputElement>) => stepPolicyInput(event, valid, parsed, current, max, setDraft),
    };
  }

  let cleanupDialogTitle = '';
  let cleanupDialogDescription: string | undefined;
  let cleanupConfirmLabel = '';
  const manualCleanupEmpty = Boolean(
    cleanup
    && !cleanup.policy
    && (!cleanup.categories || cleanup.categories.every((count) => count === 0))
    && !(cleanup.cacheBytes ?? 0),
  );
  if (cleanup) {
    const countText = number.format(cleanup.count);
    if (cleanup.policy) {
      cleanupDialogTitle = cleanup.resetSection === 'storageRetention'
        ? t('storageResetRetentionHeading')
        : t('clipboardHistoryPolicyHeading');
      cleanupDialogDescription = t(
        cleanup.count === 1 ? 'clipboardCleanupMessageOne' : 'clipboardCleanupMessage',
      ).replace('{count}', countText);
      cleanupConfirmLabel = t('clipboardCleanupApply');
    } else {
      cleanupDialogTitle = t('clipboardManualCleanup');
      cleanupDialogDescription = manualCleanupEmpty ? t('clipboardManualCleanupEmpty') : t('clipboardManualCleanupDescription');
      cleanupConfirmLabel = t('clipboardCleanupClear');
    }
  }

  return <div className="settings-sections">
    <section aria-labelledby="clipboard-storage-usage-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-storage-usage-heading">{t('storageUsageHeading')}</h2>
        <button ref={manualCleanupButton} type="button" className="settings-action clipboard-clear-records" aria-haspopup="dialog" disabled={!available || nothingToClean || heavyBusy} aria-disabled={(busy || heavyBusy) || undefined}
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
        <div className="settings-search-row" data-setting-key="storage.usage">
          <div className="storage-usage-overview">
          <div className="storage-usage-header">
            <div className="settings-field-main">
              <span className="settings-field-content">{t('clipboardStorageUsed')}</span>
              <p className="settings-field-subtitle">{storageHelp}</p>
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
      </div>
    </section>

    <section aria-labelledby="clipboard-storage-heading">
      <div className="settings-section-heading">
        <h2 id="clipboard-storage-heading">{t('clipboardHistoryStorage')}</h2>
        <button
          ref={resetRetentionButton}
          type="button"
          className="settings-action settings-section-reset"
          disabled={!available || !storage || isDefaultRetention || heavyBusy}
          aria-disabled={(busy || heavyBusy) || undefined}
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
        const restoredField = restoredFieldOnBlur.current;
        restoredFieldOnBlur.current = null;
        if (!available || !storage || cleanup || busy || heavyBusy) return;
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
        const nextPolicy = buildMergedPolicy(restoredField);
        if (nextPolicy) preview(nextPolicy);
      }}>
        <PolicyNumberField
          settingKey="storage.retentionPeriod"
          inputId={`${id}-retention`}
          label={t('clipboardHistoryAge')}
          help={t('clipboardHistoryAgeHelp')}
          unit={t('storageUnitDays')}
          maxLength={5}
          {...makePolicyProps('age', 3650, ageDraft, setAgeDraft, ageValid, ageInvalid, parsedAge, currentAge)}
        />
        <PolicyNumberField
          settingKey="storage.historyLimit"
          inputId={`${id}-limit`}
          label={t('clipboardHistoryLimit')}
          help={t('clipboardHistoryLimitHelp')}
          unit={t('storageUnitItems')}
          maxLength={8}
          {...makePolicyProps('limit', 1_000_000, limitDraft, setLimitDraft, limitValid, limitInvalid, parsedLimit, currentLimit)}
        />
        <PolicyNumberField
          settingKey="storage.storageLimit"
          inputId={`${id}-storage-limit`}
          label={t('clipboardStorageLimit')}
          help={t('clipboardStorageLimitHelp')}
          unit={t('storageUnitMb')}
          maxLength={7}
          {...makePolicyProps('storage', MAX_STORAGE_MB, storageLimitDraft, setStorageLimitDraft, storageMbValid, storageMbInvalid, parsedStorageMb, currentStorageMb)}
        />
        <PolicyNumberField
          settingKey="storage.cleanupInterval"
          inputId={`${id}-cleanup-interval`}
          label={t('storageAutoCleanupInterval')}
          help={t('storageAutoCleanupIntervalHelp')}
          unit={t('storageUnitHours')}
          maxLength={4}
          {...makePolicyProps('interval', 720, intervalDraft, setIntervalDraft, intervalValid, intervalInvalid, parsedInterval, currentInterval)}
        />
      </div>
    </section>

    <BackupSettings t={t} locale={locale} available={backupAvailable} storageUnavailable={storageUnavailable} activity={activity} onImported={reload} />

    <section aria-labelledby="storage-location-heading">
      <div className="settings-section-heading">
        <h2 id="storage-location-heading">{t('storageLocationHeading')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="storage.dataDir">
          <div className="settings-field storage-location-item">
            <div className="settings-field-main">
              <span className="settings-field-content">{t('storageDataDir')}</span>
              <p className="settings-field-subtitle">{t('storageDataDirSubtitle')}</p>
            </div>
            <div className="storage-location-detail">
              <p className="storage-location-path" title={location?.dataDir ?? undefined}>{location?.dataDir ?? '—'}</p>
              <div className="storage-location-actions">
                <button type="button" className="settings-action clipboard-icon-button" title={t('storageOpenFolder')}
                  aria-label={t('storageOpenFolder')} disabled={!locationsAvailable || locationBusy !== null}
                  onClick={() => void openDirectory('openData', 'storage_open_data_dir')}><FolderOpen aria-hidden="true" /></button>
                <button type="button" className="settings-action clipboard-icon-button" title={t('storageChangeFolder')}
                  aria-label={t('storageChangeFolder')} disabled={!locationsWritable || locationBusy !== null || heavyBusy}
                  onClick={() => void handleChangeDataDir()}><FolderSync aria-hidden="true" /></button>
                <button type="button" className="settings-action clipboard-icon-button" title={t('storageResetFolder')}
                  aria-label={t('storageResetFolder')} disabled={!locationsWritable || !location?.isCustomDataDir || locationBusy !== null || heavyBusy}
                  onClick={handleResetDataDir}><RotateCcw aria-hidden="true" /></button>
              </div>
            </div>
          </div>
        </div>
        <div className="settings-search-row" data-setting-key="storage.logDir">
          <div className="settings-field storage-location-item">
            <div className="settings-field-main">
              <span className="settings-field-content">{t('storageLogDir')}</span>
              <p className="settings-field-subtitle">{t('storageLogDirDescription')}</p>
            </div>
            <div className="storage-location-detail">
              <p className="storage-location-path" title={location?.logDir ?? undefined}>{location?.logDir ?? '—'}</p>
              <div className="storage-location-actions">
                <button type="button" className="settings-action clipboard-icon-button" title={t('storageOpenLogFolder')}
                  aria-label={t('storageOpenLogFolder')} disabled={!locationsAvailable || locationBusy !== null}
                  onClick={() => void openDirectory('openLog', 'storage_open_log_dir')}><FolderOpen aria-hidden="true" /></button>
              </div>
            </div>
          </div>
        </div>
        {locationError && <div className="settings-field" role="alert">
          <span className="settings-field-content settings-error">{t('nativeError')}</span>
          <button type="button" className="settings-action" onClick={reloadLocation}>{t('retry')}</button>
        </div>}
      </div>
    </section>

    {resetDirConfirmOpen && (() => {
      const resettingDataDir = locationBusy === 'resetData';
      const closeResetDirDialog = () => { if (!resettingDataDir) setResetDirConfirmOpen(false); };
      return <SettingsDialog role="alertdialog" destructive className="settings-cleanup-dialog" loading={resettingDataDir} loadingLabel={t('working')}
        title={t('storageResetFolderHeading')} description={t('storageResetFolderDescription')}
        onClose={closeResetDirDialog}
        onConfirm={() => void executeResetDataDir()}>
        <div className="settings-dialog-actions">
          <button type="button" data-dialog-action="cancel" data-initial-focus className="settings-action" aria-keyshortcuts="Escape" aria-disabled={resettingDataDir || undefined} onClick={closeResetDirDialog}>
            {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
          </button>
          <button type="button" data-dialog-action="confirm" className="settings-action clipboard-confirm-action" aria-keyshortcuts="Enter" aria-disabled={resettingDataDir || undefined} onClick={() => void executeResetDataDir()}>
            {t('storageResetFolderConfirm')}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
          </button>
        </div>
      </SettingsDialog>;
    })()}

    {cleanup && <SettingsDialog role="alertdialog" destructive className="settings-cleanup-dialog" loading={busy} loadingLabel={t('working')}
      title={cleanupDialogTitle} description={cleanupDialogDescription}
      onClose={close} onConfirm={confirm}>
      <form onSubmit={(event) => { event.preventDefault(); confirm(); }}>
        {cleanup.categories && !manualCleanupEmpty && <fieldset className="clipboard-cleanup-categories" aria-label={t('clipboardCleanupCategories')} disabled={busy}>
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
          <button type="button" data-dialog-action="cancel" data-initial-focus={cleanup.policy || manualCleanupEmpty ? true : undefined} className="settings-action" aria-keyshortcuts="Escape" aria-disabled={busy || undefined} onClick={close}>
            {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
          </button>
          {!manualCleanupEmpty && <button type="submit" className="settings-action clipboard-confirm-action" aria-keyshortcuts="Enter" disabled={!cleanup.policy && !mask && !clearCache} aria-disabled={busy || undefined}>
            {cleanupConfirmLabel}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
          </button>}
        </div>
      </form>
    </SettingsDialog>}
  </div>;
}
