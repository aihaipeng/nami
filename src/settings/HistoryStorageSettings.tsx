import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  Check,
  CircleAlert,
  FileText,
  Folder,
  FolderOpen,
  FolderSync,
  Image,
  Layers,
  RotateCcw,
} from 'lucide-react';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import type { MessageKey, Translate } from '../shared/i18n';
import { SETTINGS_AUTO_SAVE_DELAY_MS, registerSettingsFlush } from './autoSave';
import { BackupSettings } from './BackupSettings';
import { SettingsDialog } from './SettingsDialog';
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

function formatManualCleanupToast(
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
  { key: 'text', label: 'text', icon: FileText },
  { key: 'image', label: 'clipboardImages', icon: Image },
  { key: 'files', label: 'clipboardFiles', icon: Folder },
] as const;
const TOAST_DURATION_MS = 3000;
const RESTORED_NOTICE_MS = 4000;
const MAX_STORAGE_MB = 100_000;
type PolicyField = 'age' | 'limit' | 'storageLimit' | 'interval';

function formatNumberRangeNote(
  t: Translate,
  key: 'settingsNumberRangeError' | 'settingsNumberRestored',
  min: number,
  max: number,
  formatter: Intl.NumberFormat,
) {
  return t(key)
    .replace('{min}', formatter.format(min))
    .replace('{max}', formatter.format(max));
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

export function HistoryStorageSettings({
  t,
  available,
  storageUnavailable = false,
  locationsAvailable,
  locationsWritable = locationsAvailable,
  backupAvailable,
  locale,
  activity,
}: {
  t: Translate;
  available: boolean;
  storageUnavailable?: boolean;
  locationsAvailable: boolean;
  locationsWritable?: boolean;
  backupAvailable: boolean;
  locale: string;
  activity?: ActivityTracker;
}) {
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
  const [toast, setToast] = useState<{ id: number; text: string; error?: boolean }>();
  const [storageVersion, setStorageVersion] = useState(0);
  const [locationVersion, setLocationVersion] = useState(0);
  const [limitDraft, setLimitDraft] = useState<string | null>(null);
  const [ageDraft, setAgeDraft] = useState<string | null>(null);
  const [storageLimitDraft, setStorageLimitDraft] = useState<string | null>(null);
  const [intervalDraft, setIntervalDraft] = useState<string | null>(null);
  const [draftRevision, setDraftRevision] = useState(0);
  const [restoredField, setRestoredField] = useState<PolicyField | null>(null);
  const [cleanup, setCleanup] = useState<(Preview & { policy: Policy | null })>();
  const [mask, setMask] = useState(0);
  const [clearCache, setClearCache] = useState(false);
  const pending = useRef(false);
  const mounted = useRef(false);
  const toastSequence = useRef(0);
  const storageRequestSeq = useRef(0);
  const locationRequestSeq = useRef(0);
  const latestStorageEventSeq = useRef(0);
  const latestStorageEvent = useRef<StorageUpdate | null>(null);
  const policyAutoSaveTimer = useRef<number | null>(null);
  const restoreTimer = useRef<number | null>(null);
  const manualCleanupButton = useRef<HTMLButtonElement>(null);
  const clickingManualCleanup = useRef(false);
  const activityRef = useRef(activity);
  activityRef.current = activity;
  const inFlightPolicy = useRef<Promise<'ok' | 'blocked'> | null>(null);

  const currentLimit = storage?.limit ?? 500;
  const currentAge = storage?.maxAgeDays ?? 0;
  const currentStorageMb = storage?.maxStorageMb ?? 0;
  const currentInterval = storage?.autoCleanupIntervalHours ?? 1;

  const trimmedLimit = limitDraft?.trim() ?? null;
  const parsedLimit = Number(trimmedLimit);
  const limitValid = trimmedLimit !== null && /^\d+$/.test(trimmedLimit) && parsedLimit >= 0 && parsedLimit <= 1_000_000;
  const limitInvalid = limitDraft !== null && !limitValid;
  const canSaveLimit = limitValid && parsedLimit !== currentLimit;

  const trimmedAge = ageDraft?.trim() ?? null;
  const parsedAge = Number(trimmedAge);
  const ageValid = trimmedAge !== null && /^\d+$/.test(trimmedAge) && parsedAge >= 0 && parsedAge <= 3650;
  const ageInvalid = ageDraft !== null && !ageValid;
  const canSaveAge = ageValid && parsedAge !== currentAge;

  const trimmedStorageMb = storageLimitDraft?.trim() ?? null;
  const parsedStorageMb = Number(trimmedStorageMb);
  const storageMbValid = trimmedStorageMb !== null && /^\d+$/.test(trimmedStorageMb) && parsedStorageMb >= 0 && parsedStorageMb <= MAX_STORAGE_MB;
  const storageMbInvalid = storageLimitDraft !== null && !storageMbValid;
  const canSaveStorageMb = storageMbValid && parsedStorageMb !== currentStorageMb;

  const trimmedInterval = intervalDraft?.trim() ?? null;
  const parsedInterval = Number(trimmedInterval);
  const intervalValid = trimmedInterval !== null && /^\d+$/.test(trimmedInterval) && parsedInterval >= 0 && parsedInterval <= 720;
  const intervalInvalid = intervalDraft !== null && !intervalValid;
  const canSaveInterval = intervalValid && parsedInterval !== currentInterval;

  const hasInvalidDraft = limitInvalid || ageInvalid || storageMbInvalid || intervalInvalid;
  const hasValidPolicyChange = canSaveLimit || canSaveAge || canSaveStorageMb || canSaveInterval;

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
    if (!toast) return;
    const timer = window.setTimeout(() => { setToast(undefined); }, TOAST_DURATION_MS);
    return () => window.clearTimeout(timer);
  }, [toast]);

  const reload = () => setStorageVersion((value) => value + 1);
  const reloadLocation = () => setLocationVersion((value) => value + 1);

  function showToast(text: string, error = false) {
    toastSequence.current += 1;
    setToast({ id: toastSequence.current, text, error });
  }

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

  async function apply({ policy, token }: Preview & { policy: Policy | null }, selected?: number, shouldClearCache = false) {
    const result = await invoke<CleanupApplyResult>('records_cleanup_apply', {
      policy,
      token,
      ...(selected === undefined ? {} : { categories: selected }),
      ...(shouldClearCache ? { clearCache: true } : {}),
    });
    if (result.mediaCleanupFailed) {
      storageTasks.setCleanupFeedback({ message: 'clipboardCleanupMediaFailed', error: true });
    }
    if (!mounted.current) return;
    if (policy) {
      setStorage((previous) => previous && {
        bytes: previous.bytes,
        ...(previous.breakdown ? { breakdown: previous.breakdown } : {}),
        ...(previous.cacheBytes !== undefined ? { cacheBytes: previous.cacheBytes } : {}),
        ...policy,
      });
      setLimitDraft(null);
      setAgeDraft(null);
      setStorageLimitDraft(null);
      setIntervalDraft(null);
      clearRestoredField();
    } else {
      const toastText = formatManualCleanupToast(result, locale, number, t);
      if (toastText) showToast(toastText);
    }
    reload();
  }

  function buildMergedPolicy(): Policy | null {
    if (!available || !storage || cleanup || busy || hasInvalidDraft || !hasValidPolicyChange) return null;
    return buildPolicy({
      ...(canSaveLimit ? { limit: parsedLimit } : {}),
      ...(canSaveAge ? { maxAgeDays: parsedAge } : {}),
      ...(canSaveStorageMb ? { maxStorageMb: parsedStorageMb } : {}),
      ...(canSaveInterval ? { autoCleanupIntervalHours: parsedInterval } : {}),
    });
  }

  function preview(policy: Policy | null): Promise<'ok' | 'blocked'> {
    clearPolicyAutoSave();
    if (!available || cleanup) return Promise.resolve('ok');
    if (pending.current || storageTasks.getSnapshot().cleanupBusy !== null) return inFlightPolicy.current ?? Promise.resolve('ok');
    let outcome: 'ok' | 'blocked' = 'ok';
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

  const latestAutoSaveRef = useRef(() => {
    const nextPolicy = buildMergedPolicy();
    if (nextPolicy) void preview(nextPolicy);
  });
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
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
  }, []);

  const policyFlushRef = useRef<() => 'ok' | 'blocked' | Promise<'ok' | 'blocked'>>(() => {
    clearPolicyAutoSave();
    if (inFlightPolicy.current) return inFlightPolicy.current;
    const nextPolicy = buildMergedPolicy();
    if (!nextPolicy) return 'ok';
    return preview(nextPolicy);
  });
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
    if (hadPolicy) {
      setLimitDraft(null);
      setAgeDraft(null);
      setStorageLimitDraft(null);
      setIntervalDraft(null);
      clearRestoredField();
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

  return <div className="settings-sections">
    {toast && <div className="storage-toast" role={toast.error ? 'alert' : 'status'} aria-live={toast.error ? 'assertive' : 'polite'}>
      <span className="storage-toast-icon" data-kind={toast.error ? 'error' : 'success'} aria-hidden="true">
        {toast.error ? <CircleAlert strokeWidth={2.4} /> : <Check strokeWidth={3} />}
      </span>
      <span>{toast.text}</span>
    </div>}

    <section aria-labelledby="clipboard-storage-usage-heading">
      <h2 id="clipboard-storage-usage-heading">{t('storageUsageHeading')}</h2>
      <div className="settings-group">
        <div className="storage-usage-overview">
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
        {breakdownKinds.map(({ key, label, icon: Icon }) => {
          const usage = breakdown?.[key];
          return <div className="settings-field storage-usage-row" key={key} data-storage-kind={key}>
            <span className="storage-usage-dot" data-kind={key} aria-hidden="true" />
            <Icon className="clipboard-setting-icon" aria-hidden="true" />
            <span className="settings-field-content">{t(label)}</span>
            <div className="storage-usage-meta">
              <span className="storage-usage-count">{usage ? formatCount(usage.count) : '—'}</span>
              <span className="storage-usage-size">{usage ? storageSize(usage.bytes, locale) : '—'}</span>
            </div>
          </div>;
        })}
        <div className="settings-field storage-usage-row" data-storage-kind="cache">
          <span className="storage-usage-dot" data-kind="cache" aria-hidden="true" />
          <Layers className="clipboard-setting-icon" aria-hidden="true" />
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

    <section aria-labelledby="storage-location-heading">
      <h2 id="storage-location-heading">{t('storageLocationHeading')}</h2>
      <div className="settings-group">
        <div className="settings-field storage-location-item">
          <div className="settings-shortcut-name">
            <span className="settings-field-content">{t('storageDataDir')}</span>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('storageDataDir'))} text={t('storageDataDirHelp')} />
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
        <div className="settings-field storage-location-item">
          <div className="settings-shortcut-name">
            <span className="settings-field-content">{t('storageLogDir')}</span>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('storageLogDir'))} text={t('storageLogDirDescription')} />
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

    <section aria-labelledby="clipboard-storage-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-storage-heading">{t('clipboardHistoryStorage')}</h2>
        <button ref={manualCleanupButton} type="button" className="settings-action clipboard-clear-records" aria-haspopup="dialog" disabled={!available} aria-disabled={busy || undefined}
          onMouseDown={() => {
            clickingManualCleanup.current = true;
            requestAnimationFrame(() => { clickingManualCleanup.current = false; });
          }}
          onClick={(event) => { clickingManualCleanup.current = false; event.currentTarget.focus({ preventScroll: true }); preview(null); }}>{t('clipboardManualCleanup')}</button>
      </div>
      <div className="settings-group" onBlur={(event) => {
        if (!available || !storage || cleanup || busy) return;
        const next = event.relatedTarget as Node | null;
        if (clickingManualCleanup.current || (next && (event.currentTarget.contains(next) || next === manualCleanupButton.current))) return;
        const nextPolicy = buildMergedPolicy();
        if (nextPolicy) preview(nextPolicy);
      }}>
        <form noValidate className="settings-field" onSubmit={(event) => {
          event.preventDefault();
          clearPolicyAutoSave();
          const next = buildMergedPolicy();
          if (next) preview(next);
        }}>
          <div className="settings-shortcut-name">
            <label className="settings-field-content" htmlFor={`${id}-retention`}>{t('clipboardHistoryAge')}</label>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardHistoryAge'))} text={t('clipboardHistoryAgeHelp')} />
          </div>
          {available && storage ? <div className="settings-history-limit">
            <input id={`${id}-retention`} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={4} className="settings-text-input"
              value={ageDraft ?? String(currentAge)} readOnly={busy} aria-invalid={ageInvalid || undefined}
              aria-describedby={ageInvalid || restoredField === 'age' ? `${id}-retention-note` : undefined}
              aria-description={t('clipboardHistoryAgeHelp')}
              onFocus={() => clearRestoredField('age')}
              onChange={(event) => { setAgeDraft(event.target.value); clearRestoredField('age'); setDraftRevision((v) => v + 1); }}
              onBlur={() => {
                if (ageDraft === null) return;
                if (!ageValid) {
                  setAgeDraft(null);
                  setDraftRevision((v) => v + 1);
                  showRestoredField('age');
                } else if (parsedAge === currentAge) {
                  setAgeDraft(null);
                  setDraftRevision((v) => v + 1);
                }
              }}
              onKeyDown={(event) => stepPolicyInput(event, 'age', ageValid, parsedAge, currentAge, 3650, setAgeDraft)} />
            <span className="settings-input-unit">{t('storageUnitDays')}</span>
          </div> : <span className="settings-badge">—</span>}
        </form>
        {(ageInvalid || restoredField === 'age') && <p id={`${id}-retention-note`} className="settings-field-note" role={ageInvalid ? 'alert' : 'status'}>
          {formatNumberRangeNote(t, ageInvalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', 0, 3650, number)}
        </p>}
        <form noValidate className="settings-field" onSubmit={(event) => {
          event.preventDefault();
          clearPolicyAutoSave();
          const next = buildMergedPolicy();
          if (next) preview(next);
        }}>
          <div className="settings-shortcut-name">
            <label className="settings-field-content" htmlFor={`${id}-limit`}>{t('clipboardHistoryLimit')}</label>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardHistoryLimit'))} text={t('clipboardHistoryLimitHelp')} />
          </div>
          {available && storage ? <div className="settings-history-limit">
            <input id={`${id}-limit`} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={7} className="settings-text-input"
              value={limitDraft ?? String(currentLimit)} readOnly={busy} aria-invalid={limitInvalid || undefined}
              aria-describedby={limitInvalid || restoredField === 'limit' ? `${id}-limit-note` : undefined}
              aria-description={t('clipboardHistoryLimitHelp')}
              onFocus={() => clearRestoredField('limit')}
              onChange={(event) => { setLimitDraft(event.target.value); clearRestoredField('limit'); setDraftRevision((v) => v + 1); }}
              onBlur={() => {
                if (limitDraft === null) return;
                if (!limitValid) {
                  setLimitDraft(null);
                  setDraftRevision((v) => v + 1);
                  showRestoredField('limit');
                } else if (parsedLimit === currentLimit) {
                  setLimitDraft(null);
                  setDraftRevision((v) => v + 1);
                }
              }}
              onKeyDown={(event) => stepPolicyInput(event, 'limit', limitValid, parsedLimit, currentLimit, 1_000_000, setLimitDraft)} />
            <span className="settings-input-unit">{t('storageUnitItems')}</span>
          </div> : <span className="settings-badge">—</span>}
        </form>
        {(limitInvalid || restoredField === 'limit') && <p id={`${id}-limit-note`} className="settings-field-note" role={limitInvalid ? 'alert' : 'status'}>
          {formatNumberRangeNote(t, limitInvalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', 0, 1_000_000, number)}
        </p>}
        <form noValidate className="settings-field" onSubmit={(event) => {
          event.preventDefault();
          clearPolicyAutoSave();
          const next = buildMergedPolicy();
          if (next) preview(next);
        }}>
          <div className="settings-shortcut-name">
            <label className="settings-field-content" htmlFor={`${id}-storage-limit`}>{t('clipboardStorageLimit')}</label>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardStorageLimit'))} text={t('clipboardStorageLimitHelp')} />
          </div>
          {available && storage ? <div className="settings-history-limit">
            <input id={`${id}-storage-limit`} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={6} className="settings-text-input"
              value={storageLimitDraft ?? String(currentStorageMb)} readOnly={busy} aria-invalid={storageMbInvalid || undefined}
              aria-describedby={storageMbInvalid || restoredField === 'storageLimit' ? `${id}-storage-limit-note` : undefined}
              aria-description={t('clipboardStorageLimitHelp')}
              onFocus={() => clearRestoredField('storageLimit')}
              onChange={(event) => { setStorageLimitDraft(event.target.value); clearRestoredField('storageLimit'); setDraftRevision((v) => v + 1); }}
              onBlur={() => {
                if (storageLimitDraft === null) return;
                if (!storageMbValid) {
                  setStorageLimitDraft(null);
                  setDraftRevision((v) => v + 1);
                  showRestoredField('storageLimit');
                } else if (parsedStorageMb === currentStorageMb) {
                  setStorageLimitDraft(null);
                  setDraftRevision((v) => v + 1);
                }
              }}
              onKeyDown={(event) => stepPolicyInput(event, 'storageLimit', storageMbValid, parsedStorageMb, currentStorageMb, MAX_STORAGE_MB, setStorageLimitDraft)} />
            <span className="settings-input-unit">{t('storageUnitMb')}</span>
          </div> : <span className="settings-badge">—</span>}
        </form>
        {(storageMbInvalid || restoredField === 'storageLimit') && <p id={`${id}-storage-limit-note`} className="settings-field-note" role={storageMbInvalid ? 'alert' : 'status'}>
          {formatNumberRangeNote(t, storageMbInvalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', 0, MAX_STORAGE_MB, number)}
        </p>}
        <form noValidate className="settings-field" onSubmit={(event) => {
          event.preventDefault();
          clearPolicyAutoSave();
          const next = buildMergedPolicy();
          if (next) preview(next);
        }}>
          <div className="settings-shortcut-name">
            <label className="settings-field-content" htmlFor={`${id}-cleanup-interval`}>{t('storageAutoCleanupInterval')}</label>
            <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('storageAutoCleanupInterval'))} text={t('storageAutoCleanupIntervalHelp')} />
          </div>
          {available && storage ? <div className="settings-history-limit">
            <input id={`${id}-cleanup-interval`} type="text" inputMode="numeric" pattern="[0-9]+" maxLength={3} className="settings-text-input"
              value={intervalDraft ?? String(currentInterval)} readOnly={busy} aria-invalid={intervalInvalid || undefined}
              aria-describedby={intervalInvalid || restoredField === 'interval' ? `${id}-cleanup-interval-note` : undefined}
              aria-description={t('storageAutoCleanupIntervalHelp')}
              onFocus={() => clearRestoredField('interval')}
              onChange={(event) => { setIntervalDraft(event.target.value); clearRestoredField('interval'); setDraftRevision((v) => v + 1); }}
              onBlur={() => {
                if (intervalDraft === null) return;
                if (!intervalValid) {
                  setIntervalDraft(null);
                  setDraftRevision((v) => v + 1);
                  showRestoredField('interval');
                } else if (parsedInterval === currentInterval) {
                  setIntervalDraft(null);
                  setDraftRevision((v) => v + 1);
                }
              }}
              onKeyDown={(event) => stepPolicyInput(event, 'interval', intervalValid, parsedInterval, currentInterval, 720, setIntervalDraft)} />
            <span className="settings-input-unit">{t('storageUnitHours')}</span>
          </div> : <span className="settings-badge">—</span>}
        </form>
        {(intervalInvalid || restoredField === 'interval') && <p id={`${id}-cleanup-interval-note`} className="settings-field-note" role={intervalInvalid ? 'alert' : 'status'}>
          {formatNumberRangeNote(t, intervalInvalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', 0, 720, number)}
        </p>}
        {feedback && <p className="settings-field-note" role={feedback.error ? 'alert' : 'status'}>{t(feedback.message)}</p>}
      </div>
    </section>

    <BackupSettings t={t} available={backupAvailable} storageUnavailable={storageUnavailable} activity={activity} onImported={reload} />

    {cleanup && <SettingsDialog role="alertdialog" className="settings-cleanup-dialog" loading={busy} loadingLabel={t('working')} title={t(cleanup.policy ? 'clipboardHistoryPolicyHeading' : 'clipboardManualCleanup')}
      description={cleanup.policy ? t(cleanup.count === 1 ? 'clipboardCleanupMessageOne' : 'clipboardCleanupMessage').replace('{count}', number.format(cleanup.count)) : undefined} onClose={close} onKeyDown={(event) => {
        if (event.defaultPrevented || event.nativeEvent.isComposing || event.keyCode === 229) return;
        if (event.key === 'Escape') {
          event.preventDefault();
          if (!event.repeat) close();
        } else if (event.key === 'Enter' && !cleanup.policy) {
          if (event.target instanceof HTMLButtonElement) return;
          event.preventDefault();
          if (!event.repeat) confirm();
        }
      }}>
      <form onSubmit={(event) => { event.preventDefault(); confirm(); }}>
        {cleanup.categories && <fieldset className="clipboard-cleanup-categories" aria-label={t('clipboardCleanupCategories')} disabled={busy}>
          {cleanup.categories.map((count, index) => <label className="clipboard-cleanup-category" key={categories[index]}>
            <input type="checkbox" className="settings-checkbox" checked={Boolean(mask & (1 << index))} disabled={!count}
              onChange={(event) => { event.currentTarget.focus({ preventScroll: true }); setMask((current) => current ^ (1 << index)); }} />
            <span>{t(categories[index])}</span><span className="clipboard-cleanup-count">{number.format(count)}</span>
          </label>)}
          <label className="clipboard-cleanup-category" key="cache">
            <input type="checkbox" className="settings-checkbox" checked={clearCache} disabled={!cleanup.cacheBytes}
              onChange={(event) => { event.currentTarget.focus({ preventScroll: true }); setClearCache(event.target.checked); }} />
            <span>{t('storageCache')}</span><span className="clipboard-cleanup-count">{storageSize(cleanup.cacheBytes ?? 0, locale)}</span>
          </label>
        </fieldset>}
        <div className="settings-dialog-actions">
          <button type="button" data-initial-focus className="settings-action" aria-keyshortcuts="Escape" aria-disabled={busy || undefined} onClick={close}>
            {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
          </button>
          <button type="submit" className="settings-action clipboard-confirm-action" aria-keyshortcuts={!cleanup.policy ? 'Enter' : undefined} disabled={!cleanup.policy && !mask && !clearCache} aria-disabled={busy || undefined}>
            {t(cleanup.policy ? 'clipboardCleanupApply' : 'clipboardCleanupClear')}{!cleanup.policy && <span className="keycaps" aria-hidden="true"><kbd>↵</kbd></span>}
          </button>
        </div>
      </form>
    </SettingsDialog>}
  </div>;
}
