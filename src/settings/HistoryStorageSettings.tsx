import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  Trash2,
} from 'lucide-react';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import type { MessageKey, Translate } from '../shared/i18n';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { HistoryIcon } from '../translation/HistoryIcon';
import { registerSettingsFlush } from './autoSave';
import { SettingsDialog } from './SettingsDialog';
import { SettingsField, SettingsHelpTip } from './SettingsField';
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
};
type CategoryUsage = { bytes: number; count: number };
type StatusStorageBreakdown = {
  ordinary: CategoryUsage;
  bookmarked: CategoryUsage;
  pinned: CategoryUsage;
  pinnedBookmarked?: CategoryUsage;
};
type StorageBreakdown = {
  text: CategoryUsage;
  image: CategoryUsage;
  files: CategoryUsage;
  status?: StatusStorageBreakdown;
};
type StorageUpdate = { bytes: number; breakdown?: StorageBreakdown; cacheBytes?: number };
type Storage = Policy & StorageUpdate;
type StorageUpdatePayload = number | StorageUpdate;
type Preview = { count: number; token: string };
type StorageRowKind = 'text' | 'image' | 'files';
type StorageCleanupTarget = 'text' | 'image' | 'files' | 'ordinary';
type StorageCleanupPreview = {
  token: string;
  count: number;
  bytes: number;
  protectedCount: number;
  protectedBytes: number;
};
type CleanupDialogState =
  | { mode: 'policy'; count: number; token: string; policy: Policy }
  | { mode: 'cache'; cacheBytes: number }
  | {
    mode: 'target';
    target: StorageCleanupTarget;
    label: string;
    preview: StorageCleanupPreview;
    fromTotal?: boolean;
    includeProtected: boolean;
  };
type StorageDisplayRow = {
  kind: StorageRowKind;
  labelKey: MessageKey;
  target: StorageCleanupTarget;
  count: number | null;
  bytes: number | null;
  barBytes: number | null;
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

const RETENTION_LIMIT_PRESETS = [0, 100, 500, 1000, 5000, 10000] as const;
const RETENTION_AGE_PRESETS = [0, 1, 7, 30, 90, 365] as const;
const STORAGE_AUTO_REFRESH_INTERVAL_MS = 10 * 60 * 1000;

function buildStorageRows(storage: Storage | undefined): StorageDisplayRow[] {
  const breakdown = storage?.breakdown;
  return [
    { kind: 'text', labelKey: 'text', target: 'text', count: breakdown?.text.count ?? null, bytes: breakdown?.text.bytes ?? null, barBytes: breakdown?.text.bytes ?? null },
    { kind: 'image', labelKey: 'clipboardImages', target: 'image', count: breakdown?.image.count ?? null, bytes: breakdown?.image.bytes ?? null, barBytes: breakdown?.image.bytes ?? null },
    { kind: 'files', labelKey: 'clipboardFiles', target: 'files', count: breakdown?.files.count ?? null, bytes: breakdown?.files.bytes ?? null, barBytes: breakdown?.files.bytes ?? null },
  ];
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

type CleanupDialogMeta = {
  title: string;
  description?: string;
  confirmLabel: string;
  destructive: boolean;
  empty: boolean;
};

function cleanupEffectiveCount(preview: StorageCleanupPreview, includeProtected: boolean): number {
  return includeProtected ? preview.count + preview.protectedCount : preview.count;
}

function describeCleanupDialog(
  cleanup: CleanupDialogState,
  locale: string,
  number: Intl.NumberFormat,
  t: Translate,
): CleanupDialogMeta {
  if (cleanup.mode === 'policy') {
    const countText = number.format(cleanup.count);
    const title = t('clipboardHistoryPolicyHeading');
    const description = t(
      cleanup.count === 1 ? 'clipboardCleanupMessageOne' : 'clipboardCleanupMessage',
    ).replace('{count}', countText);
    return {
      title,
      description,
      confirmLabel: t('clipboardCleanupApply'),
      destructive: true,
      empty: false,
    };
  }
  if (cleanup.mode === 'cache') {
    return {
      title: t('storageClearCacheHeading'),
      description: t('storageClearCacheDescription').replace('{size}', storageSize(cleanup.cacheBytes, locale)),
      confirmLabel: t('storageClearCacheConfirm'),
      destructive: false,
      empty: false,
    };
  }
  const { label, preview, fromTotal, includeProtected } = cleanup;
  const hasProtected = preview.protectedCount > 0;
  const effectiveCount = cleanupEffectiveCount(preview, includeProtected);
  const effectiveBytes = includeProtected ? preview.bytes + preview.protectedBytes : preview.bytes;
  const empty = preview.count === 0 && !hasProtected;
  const confirmLabel = t('clipboardCleanupClear');
  const formatCountAndSize = (count: number, bytes: number, oneKey: MessageKey, manyKey: MessageKey) => (
    t(count === 1 ? oneKey : manyKey)
      .replace('{count}', number.format(count))
      .replace('{size}', storageSize(bytes, locale))
  );
  const title = fromTotal
    ? t('storageClearAllHistoryHeading')
    : t('storageClearTargetHeading').replace('{label}', label);
  let description: string;
  if (effectiveCount === 0 && hasProtected) {
    description = t('storageClearTargetProtectedOnlyDescription');
  } else if (effectiveCount === 0) {
    description = t('storageClearTargetEmpty');
  } else if (!includeProtected && hasProtected) {
    description = formatCountAndSize(effectiveCount, effectiveBytes, 'storageClearTargetDescriptionOrdinaryOnlyOne', 'storageClearTargetDescriptionOrdinaryOnly');
  } else {
    description = formatCountAndSize(effectiveCount, effectiveBytes, 'storageClearTargetDescriptionOne', 'storageClearTargetDescription');
  }
  return { title, description, confirmLabel, destructive: true, empty };
}

export type HistoryStorageSettingsProps = {
  t: Translate;
  available: boolean;
  storageUnavailable?: boolean;
  locale: string;
  activity?: ActivityTracker;
  refreshSignal?: number;
};

export function HistoryStorageSettings({
  t,
  available,
  storageUnavailable = false,
  locale,
  activity,
  refreshSignal = 0,
}: HistoryStorageSettingsProps) {
  const toast = useSettingsToast();
  const id = useId();
  const storageTasks = useStorageTaskStore();
  const taskState = useStorageTaskSnapshot(storageTasks);
  const busy = taskState.cleanupBusy !== null;
  const heavyBusy = storageTasks.hasHeavyTask();
  const [storage, setStorage] = useState<Storage>();
  const [storageError, setStorageError] = useState(false);
  const [openMenu, setOpenMenu] = useState<'limit' | 'age' | null>(null);
  const [storageVersion, setStorageVersion] = useState(0);
  const [cleanup, setCleanup] = useState<CleanupDialogState>();
  const pending = useRef(false);
  const mounted = useRef(false);
  const storageRequestSeq = useRef(0);
  const storageFetching = useRef(false);
  const latestStorageEventSeq = useRef(0);
  const latestStorageEvent = useRef<StorageUpdate | null>(null);
  const activityRef = useRef(activity);
  activityRef.current = activity;
  const inFlightPolicy = useRef<Promise<'ok' | 'blocked'> | null>(null);

  const currentLimit = storage?.limit ?? 0;
  const currentAge = storage?.maxAgeDays ?? 0;

  const number = useMemo(() => new Intl.NumberFormat(locale), [locale]);
  const displayRows = buildStorageRows(storage);
  const breakdown = storage?.breakdown;
  const historyTotalCount = breakdown
    ? breakdown.text.count + breakdown.image.count + breakdown.files.count
    : null;
  const historyTotalBytes = breakdown
    ? breakdown.text.bytes + breakdown.image.bytes + breakdown.files.bytes
    : (storage ? storage.bytes : null);
  const cacheBytes = storage ? (storage.cacheBytes ?? 0) : null;
  const combinedTotalBytes = historyTotalBytes !== null ? historyTotalBytes + (cacheBytes ?? 0) : null;
  const barTotal = displayRows.reduce((sum, row) => sum + (row.barBytes ?? 0), 0) + (cacheBytes ?? 0);

  const limitItems = useMemo(() => {
    const defaultTag = t('settingsDefaultTag');
    return RETENTION_LIMIT_PRESETS.map((value) => ({
      code: String(value),
      name: value === 0 ? t('retentionUnlimited') : t('storageItemCount').replace('{count}', number.format(value)),
      ...(value === 0 ? { hint: defaultTag } : {}),
    }));
  }, [number, t]);

  const ageItems = useMemo(() => {
    const defaultTag = t('settingsDefaultTag');
    const formatAge = (days: number) => {
      if (days === 0) return t('retentionForever');
      if (days === 1) return t('retentionDayOne');
      if (days === 90) return t('retentionMonths').replace('{count}', '3');
      if (days === 365) return t('retentionYearOne');
      return t('retentionDays').replace('{count}', String(days));
    };
    return RETENTION_AGE_PRESETS.map((days) => ({
      code: String(days),
      name: formatAge(days),
      ...(days === 0 ? { hint: defaultTag } : {}),
    }));
  }, [t]);

  useEffect(() => { setOpenMenu(null); }, [locale]);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => registerSettingsFlush(() => inFlightPolicy.current ?? 'ok'), []);

  const requestStorageInfo = ({ silent = false }: { silent?: boolean } = {}) => {
    if (!available) return () => {};
    let current = true;
    const endActivity = silent ? () => {} : beginActivity(activityRef.current);
    const requestSeq = ++storageRequestSeq.current;
    const eventSeqAtStart = latestStorageEventSeq.current;
    storageFetching.current = true;
    if (!silent) setStorageError(false);
    void invoke<Storage>('records_storage_info').then(
      (value) => {
        if (!mounted.current || !current || !value || requestSeq !== storageRequestSeq.current) return;
        const newerEvent = latestStorageEventSeq.current > eventSeqAtStart ? latestStorageEvent.current : null;
        setStorage(newerEvent ? mergeStorageUpdate(value, newerEvent) : value);
        setStorageError(false);
      },
      () => {
        if (mounted.current && current && requestSeq === storageRequestSeq.current && !silent) {
          setStorageError(true);
        }
      },
    ).finally(() => {
      if (requestSeq === storageRequestSeq.current) {
        storageFetching.current = false;
      }
      endActivity();
    });
    return () => {
      current = false;
      if (requestSeq === storageRequestSeq.current) {
        storageFetching.current = false;
      }
      endActivity();
    };
  };

  const requestStorageInfoRef = useRef(requestStorageInfo);
  requestStorageInfoRef.current = requestStorageInfo;

  const reload = () => setStorageVersion((value) => value + 1);

  useEffect(() => {
    if (!available) return;
    return requestStorageInfoRef.current();
  }, [available, storageVersion, refreshSignal]);

  useEffect(() => {
    if (!available) return;
    const timer = window.setInterval(() => {
      if (document.hidden || storageFetching.current || storageTasks.hasHeavyTask()) return;
      requestStorageInfoRef.current({ silent: true });
    }, STORAGE_AUTO_REFRESH_INTERVAL_MS);
    return () => {
      window.clearInterval(timer);
    };
  }, [available, storageTasks]);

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

  function buildPolicy(overrides: Partial<{ limit: number; maxAgeDays: number }>): Policy {
    const nextLimit = overrides.limit ?? currentLimit;
    const nextAge = overrides.maxAgeDays ?? currentAge;
    return {
      limit: nextLimit,
      ...(nextAge > 0 ? { maxAgeDays: nextAge } : {}),
    };
  }

  async function perform(kind: CleanupBusyKind, action: () => Promise<void>) {
    if (pending.current || storageTasks.hasHeavyTask()) return;
    pending.current = true;
    storageTasks.setCleanupBusy(kind);
    const endActivity = beginActivity(activityRef.current);
    try { await action(); }
    catch (error) {
      const stale = errorCode(error) === 'clipboard_cleanup_changed';
      toast.error(t(stale ? 'clipboardCleanupChanged' : 'clipboardCleanupFailed'));
      if (mounted.current && stale) {
        reload();
      }
    } finally {
      endActivity();
      pending.current = false;
      storageTasks.setCleanupBusy(null);
    }
  }

  function setCleanupDialog(next?: CleanupDialogState) {
    setCleanup(next);
  }

  function applyPolicyToStorage(policy: Policy) {
    setStorage((previous) => previous && {
      bytes: previous.bytes,
      ...(previous.breakdown ? { breakdown: previous.breakdown } : {}),
      ...(previous.cacheBytes !== undefined ? { cacheBytes: previous.cacheBytes } : {}),
      limit: policy.limit,
      maxAgeDays: policy.maxAgeDays,
    });
  }

  function notifyCleanupResult(result: CleanupApplyResult | undefined, isPolicy: boolean) {
    if (result?.mediaCleanupFailed) {
      toast.error(t('clipboardCleanupMediaFailed'));
    }
    if (!result) return;
    if (!isPolicy) {
      const noticeText = formatManualCleanupMessage(result, locale, number, t);
      if (noticeText) toast.success(noticeText);
    } else if (result.removed > 0) {
      const noticeText = formatManualCleanupMessage(result, locale, number, t);
      toast.success(noticeText ?? t('clipboardRetentionUpdated'));
    }
  }

  async function applyPolicyCleanup(
    dialog: Extract<CleanupDialogState, { mode: 'policy' }>,
  ) {
    const result = await invoke<CleanupApplyResult>('records_cleanup_apply', {
      policy: dialog.policy,
      token: dialog.token,
    });
    notifyCleanupResult(result, true);
    if (!mounted.current) return;
    applyPolicyToStorage(dialog.policy);
    reload();
  }

  async function applyCacheCleanup() {
    const result = await invoke<CleanupApplyResult>('records_cleanup_apply', {
      policy: null,
      clearCache: true,
      token: '',
    });
    notifyCleanupResult(result, false);
    if (mounted.current) reload();
  }

  async function applyTargetCleanup(
    dialog: Extract<CleanupDialogState, { mode: 'target' }>,
  ) {
    const result = await invoke<CleanupApplyResult>('records_storage_cleanup_apply', {
      target: dialog.target,
      ...(dialog.includeProtected ? { includeProtected: true } : {}),
      token: dialog.preview.token,
    });
    notifyCleanupResult(result, false);
    if (mounted.current) reload();
  }

  function previewPolicy(policy: Policy): Promise<'ok' | 'blocked'> {
    if (!available || !storage || cleanup) return Promise.resolve('ok');
    if (pending.current || storageTasks.hasHeavyTask()) return inFlightPolicy.current ?? Promise.resolve('ok');
    let outcome: 'ok' | 'blocked' = 'ok';
    const task = perform('preview-policy', async () => {
      const result = await invoke<Preview>('records_cleanup_preview', { policy });
      const candidate: Extract<CleanupDialogState, { mode: 'policy' }> = {
        mode: 'policy',
        count: result.count,
        token: result.token,
        policy,
      };
      if (!candidate.count) {
        storageTasks.setCleanupBusy('apply');
        await applyPolicyCleanup(candidate);
      } else if (mounted.current) {
        setCleanupDialog(candidate);
        outcome = 'blocked';
      }
    }).then(() => outcome);
    inFlightPolicy.current = task;
    void task.finally(() => {
      if (inFlightPolicy.current === task) inFlightPolicy.current = null;
    });
    return task;
  }

  function openCacheCleanup() {
    if (!available || !storage || cleanup || pending.current || storageTasks.hasHeavyTask()) return;
    const bytes = storage.cacheBytes ?? 0;
    if (bytes <= 0) return;
    setCleanupDialog({ mode: 'cache', cacheBytes: bytes });
  }

  function openTargetCleanup(target: StorageCleanupTarget, label: string, fromTotal = false) {
    if (!available || cleanup || pending.current || storageTasks.hasHeavyTask()) return;
    void perform('preview-manual', async () => {
      const result = await invoke<StorageCleanupPreview>('records_storage_cleanup_preview', { target });
      if (!mounted.current) return;
      setCleanupDialog({
        mode: 'target',
        target,
        label,
        preview: result,
        fromTotal,
        includeProtected: false,
      });
    });
  }

  function openRowCleanup(row: StorageDisplayRow) {
    openTargetCleanup(row.target, t(row.labelKey), false);
  }

  function openTotalCleanup() {
    if ((historyTotalCount ?? 0) <= 0) return;
    openTargetCleanup('ordinary', t('storageHistoryHeading'), true);
  }

  function close() {
    if (pending.current) return;
    setCleanupDialog(undefined);
  }

  const canConfirmCleanup = (() => {
    if (!cleanup) return false;
    if (cleanup.mode === 'policy') return true;
    if (cleanup.mode === 'cache') return cleanup.cacheBytes > 0;
    return cleanupEffectiveCount(cleanup.preview, cleanup.includeProtected) > 0;
  })();

  function confirm() {
    if (!cleanup || !canConfirmCleanup) return;
    void perform('apply', async () => {
      try {
        if (cleanup.mode === 'policy') await applyPolicyCleanup(cleanup);
        else if (cleanup.mode === 'cache') await applyCacheCleanup();
        else await applyTargetCleanup(cleanup);
      } finally {
        if (mounted.current) {
          setCleanupDialog(undefined);
        }
      }
    });
  }

  const cleanupDialog = cleanup ? describeCleanupDialog(cleanup, locale, number, t) : null;
  const totalDisplayText = (() => {
    if (storageUnavailable || storageError) return t('clipboardStorageUnavailable');
    if (combinedTotalBytes !== null) return storageSize(combinedTotalBytes, locale);
    return '—';
  })();

  function formatCount(count: number) {
    return count === 1 ? t('storageItemCountOne') : t('storageItemCount').replace('{count}', number.format(count));
  }

  function renderCleanupTrigger(actionLabel: string, disabled: boolean, onTrigger: () => void) {
    return <button
      type="button"
      className="storage-usage-delete"
      aria-label={actionLabel}
      aria-haspopup="dialog"
      disabled={disabled}
      onClick={onTrigger}
    >
      <Trash2 aria-hidden="true" />
    </button>;
  }

  const totalEmpty = (historyTotalCount ?? 0) <= 0;
  const retentionReady = available && Boolean(storage);
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');

  return <>
    <section aria-labelledby="clipboard-storage-usage-heading">
      <div className="settings-section-heading">
        <div className="settings-section-title-wrap">
          <h2 id="clipboard-storage-usage-heading">{t('storageUsageCleanupHeading')}</h2>
          <SettingsHelpTip text={t('storageDiskUsageHelp')} />
        </div>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="storage.usage">
          <div className="storage-usage-overview">
            <div className="storage-usage-header">
              <span className="storage-usage-label">{t('storageHistoryTotal')}</span>
              <div className="storage-usage-bar" aria-hidden="true">
                {barTotal > 0 && displayRows.map((row) => {
                  const bytes = row.barBytes ?? 0;
                  if (!bytes) return null;
                  return <span key={row.kind} className="storage-usage-segment" data-kind={row.kind} style={{ width: `${(bytes / barTotal) * 100}%` }} />;
                })}
                {barTotal > 0 && (cacheBytes ?? 0) > 0 && (
                  <span key="cache" className="storage-usage-segment" data-kind="cache" style={{ width: `${((cacheBytes ?? 0) / barTotal) * 100}%` }} />
                )}
              </div>
              <div className="storage-usage-meta">
                <span className="storage-usage-total" aria-live="polite">{totalDisplayText}</span>
                {renderCleanupTrigger(
                  t('storageCleanOrdinaryAction'),
                  !available || !storage || totalEmpty || heavyBusy || busy,
                  openTotalCleanup,
                )}
              </div>
            </div>
          </div>
        </div>
        {displayRows.map((row) => {
          const rowLabel = t(row.labelKey);
          const rowEmpty = (row.count ?? 0) <= 0;
          const deleteLabel = t('storageRowCleanupAction').replace('{label}', rowLabel);
          return <div className="settings-field storage-usage-row" key={row.kind} data-storage-kind={row.kind}>
            <span className="storage-usage-dot" data-kind={row.kind} aria-hidden="true" />
            <div className="settings-field-main">
              <span className="settings-field-content">{rowLabel}</span>
            </div>
            <div className="storage-usage-meta">
              <span className="storage-usage-size">{row.bytes !== null ? storageSize(row.bytes, locale) : '—'}</span>
              {renderCleanupTrigger(
                deleteLabel,
                !available || !storage || rowEmpty || heavyBusy || busy,
                () => openRowCleanup(row),
              )}
            </div>
          </div>;
        })}
        <div className="settings-search-row" data-setting-key="storage.cache">
          <div className="settings-field storage-usage-row" data-storage-kind="cache">
            <span className="storage-usage-dot" data-kind="cache" aria-hidden="true" />
            <div className="settings-field-main">
              <span className="settings-field-content">{t('storageCacheRowLabel')}</span>
            </div>
            <div className="storage-usage-meta">
              <span className="storage-usage-size">{cacheBytes !== null ? storageSize(cacheBytes, locale) : '—'}</span>
              {renderCleanupTrigger(
                t('storageClearCacheConfirm'),
                !available || !storage || (cacheBytes ?? 0) <= 0 || heavyBusy || busy,
                openCacheCleanup,
              )}
            </div>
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
        <div className="settings-section-title-wrap">
          <h2 id="clipboard-storage-heading">{t('clipboardHistoryStorage')}</h2>
          <SettingsHelpTip text={t('clipboardHistoryStorageDescription')} />
        </div>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="storage.historyLimit">
          <SettingsField label={t('clipboardHistoryLimit')}>
            {retentionReady ? (
              <SearchableDropdown
                id={`${id}-limit`}
                label={t('clipboardHistoryLimit')}
                value={String(currentLimit)}
                valueLabel={limitItems.some((item) => item.code === String(currentLimit)) ? undefined : formatCount(currentLimit)}
                items={limitItems}
                open={openMenu === 'limit'}
                onOpenChange={(next) => setOpenMenu(next ? 'limit' : null)}
                onChange={(value) => {
                  const limit = Number(value);
                  if (Number.isInteger(limit) && limit !== currentLimit) {
                    void previewPolicy(buildPolicy({ limit }));
                  }
                }}
                t={t}
                side="bottom"
                align="end"
                searchable={false}
                disabled={busy || heavyBusy}
                menuWidth={156}
                settings
              />
            ) : (
              <span className="settings-badge">{available ? '—' : unavailableLabel}</span>
            )}
          </SettingsField>
        </div>
        <div className="settings-search-row" data-setting-key="storage.retentionPeriod">
          <SettingsField label={t('clipboardHistoryAge')}>
            {retentionReady ? (
              <SearchableDropdown
                id={`${id}-retention`}
                label={t('clipboardHistoryAge')}
                value={String(currentAge)}
                valueLabel={ageItems.some((item) => item.code === String(currentAge)) ? undefined : t('retentionDays').replace('{count}', String(currentAge))}
                items={ageItems}
                open={openMenu === 'age'}
                onOpenChange={(next) => setOpenMenu(next ? 'age' : null)}
                onChange={(value) => {
                  const maxAgeDays = Number(value);
                  if (Number.isInteger(maxAgeDays) && maxAgeDays !== currentAge) {
                    void previewPolicy(buildPolicy({ maxAgeDays }));
                  }
                }}
                t={t}
                side="bottom"
                align="end"
                searchable={false}
                disabled={busy || heavyBusy}
                menuWidth={148}
                settings
              />
            ) : (
              <span className="settings-badge">{available ? '—' : unavailableLabel}</span>
            )}
          </SettingsField>
        </div>
      </div>
    </section>

    {cleanup && cleanupDialog && <SettingsDialog role={cleanupDialog.destructive ? 'alertdialog' : 'dialog'} destructive={cleanupDialog.destructive} className="settings-cleanup-dialog" loading={busy} loadingLabel={t('working')}
      title={cleanupDialog.title} icon={<HistoryIcon name="trash" />} description={cleanupDialog.description}
      onClose={close}>
      {cleanup.mode === 'target' && cleanup.preview.protectedCount > 0 && (
        <label className="settings-cleanup-option" htmlFor={`${id}-include-protected`}>
          <input
            id={`${id}-include-protected`}
            type="checkbox"
            className="settings-sv-check"
            checked={cleanup.includeProtected}
            disabled={busy}
            onChange={(event) => {
              const checked = event.target.checked;
              setCleanup((previous) => (previous && previous.mode === 'target' ? { ...previous, includeProtected: checked } : previous));
            }}
          />
          <span>{t('storageIncludeProtectedOption')}</span>
        </label>
      )}
      <div className="settings-dialog-actions">
        <button type="button" data-dialog-action="cancel" data-initial-focus className="settings-action" aria-disabled={busy || undefined} onClick={close}>
          {t('clipboardCancel')}
        </button>
        {!cleanupDialog.empty && <button
          type="button"
          data-dialog-action="confirm"
          className={cleanupDialog.destructive ? 'settings-action clipboard-confirm-action' : 'settings-action'}
          disabled={!canConfirmCleanup}
          aria-disabled={busy || undefined}
          onClick={confirm}
        >
          {cleanupDialog.confirmLabel}
        </button>}
      </div>
    </SettingsDialog>}
  </>;
}
