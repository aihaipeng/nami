import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  Trash2,
} from 'lucide-react';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import type { MessageKey, Translate } from '../shared/i18n';
import { SearchableDropdown } from '../shared/SearchableDropdown';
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
type StorageBreakdown = {
  text: CategoryUsage;
  image: CategoryUsage;
  files: CategoryUsage;
};
type StorageUpdate = { bytes: number; breakdown?: StorageBreakdown; cacheBytes?: number };
type Storage = Policy & StorageUpdate;
type StorageUpdatePayload = number | StorageUpdate;
type Preview = { count: number; token: string };
type StorageRowKind = 'text' | 'image' | 'files';
type CleanupDialogState = {
  count: number;
  token: string;
  policy: Policy;
};
type StorageMetricMode = 'count' | 'size';
type StorageDisplayRow = {
  kind: StorageRowKind;
  labelKey: MessageKey;
  count: number | null;
  bytes: number | null;
};
type CleanupApplyResult = {
  removed: number;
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

function formatCleanupMessage(
  result: CleanupApplyResult,
  number: Intl.NumberFormat,
  t: Translate,
): string | null {
  if (result.removed <= 0) return null;
  const key = result.removed === 1 ? 'storageManualCleanedOneNoBytes' : 'storageManualCleanedNoBytes';
  return t(key).replace('{count}', number.format(result.removed));
}

const RETENTION_LIMIT_PRESETS = [0, 100, 500, 1000, 5000, 10000] as const;
const RETENTION_AGE_PRESETS = [0, 1, 7, 30, 90, 365] as const;
const STORAGE_AUTO_REFRESH_INTERVAL_MS = 10 * 60 * 1000;

function storageSizeParts(bytes: number, locale: string): { value: string; unit: string } {
  if (bytes < 1000) return { value: String(bytes), unit: 'B' };
  let value = bytes;
  const formatter = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 });
  for (const unit of ['KB', 'MB', 'GB', 'TB'] as const) {
    value /= 1000;
    if (value < 1000 || unit === 'TB') return { value: formatter.format(value), unit };
  }
  return { value: String(bytes), unit: 'B' };
}

function storageSize(bytes: number, locale: string): string {
  const parts = storageSizeParts(bytes, locale);
  return `${parts.value} ${parts.unit}`;
}

function buildStorageRows(storage: Storage | undefined): StorageDisplayRow[] {
  const breakdown = storage?.breakdown;
  return [
    { kind: 'text', labelKey: 'text', count: breakdown?.text.count ?? null, bytes: breakdown?.text.bytes ?? null },
    { kind: 'image', labelKey: 'clipboardImages', count: breakdown?.image.count ?? null, bytes: breakdown?.image.bytes ?? null },
    { kind: 'files', labelKey: 'clipboardFiles', count: breakdown?.files.count ?? null, bytes: breakdown?.files.bytes ?? null },
  ];
}

type CleanupDialogMeta = {
  title: string;
  description: string;
  confirmLabel: string;
};

function describeCleanupDialog(
  cleanup: CleanupDialogState,
  number: Intl.NumberFormat,
  t: Translate,
): CleanupDialogMeta {
  const countText = number.format(cleanup.count);
  return {
    title: t('clipboardHistoryPolicyHeading'),
    description: t(
      cleanup.count === 1 ? 'clipboardCleanupMessageOne' : 'clipboardCleanupMessage',
    ).replace('{count}', countText),
    confirmLabel: t('clipboardCleanupApply'),
  };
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
  const [metricMode, setMetricMode] = useState<StorageMetricMode>('count');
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
    : null;
  const barSegments = displayRows
    .map((row) => ({ kind: row.kind, weight: metricMode === 'size' ? (row.bytes ?? 0) : (row.count ?? 0) }))
    .filter((segment) => segment.weight > 0);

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

  function notifyCleanupResult(result: CleanupApplyResult | undefined) {
    if (result?.mediaCleanupFailed) {
      toast.error(t('clipboardCleanupMediaFailed'));
    }
    if (!result || result.removed <= 0) return;
    const noticeText = formatCleanupMessage(result, number, t);
    toast.success(noticeText ?? t('clipboardRetentionUpdated'));
  }

  async function applyPolicyCleanup(dialog: CleanupDialogState) {
    const result = await invoke<CleanupApplyResult>('records_cleanup_apply', {
      policy: dialog.policy,
      token: dialog.token,
    });
    notifyCleanupResult(result);
    if (!mounted.current) return;
    applyPolicyToStorage(dialog.policy);
    reload();
  }

  function previewPolicy(policy: Policy): Promise<'ok' | 'blocked'> {
    if (!available || !storage || cleanup) return Promise.resolve('ok');
    if (pending.current || storageTasks.hasHeavyTask()) return inFlightPolicy.current ?? Promise.resolve('ok');
    let outcome: 'ok' | 'blocked' = 'ok';
    const task = perform('preview-policy', async () => {
      const result = await invoke<Preview>('records_cleanup_preview', { policy });
      const candidate: CleanupDialogState = {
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

  function close() {
    if (pending.current) return;
    setCleanupDialog(undefined);
  }

  function confirm() {
    if (!cleanup) return;
    void perform('apply', async () => {
      try {
        await applyPolicyCleanup(cleanup);
      } finally {
        if (mounted.current) {
          setCleanupDialog(undefined);
        }
      }
    });
  }

  const cleanupDialog = cleanup ? describeCleanupDialog(cleanup, number, t) : null;
  const usageUnavailable = storageUnavailable || storageError;
  const sizeTotalParts = !usageUnavailable && historyTotalBytes !== null
    ? storageSizeParts(historyTotalBytes, locale)
    : null;
  const totalDisplayText = (() => {
    if (usageUnavailable) return t('clipboardStorageUnavailable');
    if (metricMode === 'size') {
      return sizeTotalParts ? sizeTotalParts.value : '—';
    }
    if (historyTotalCount !== null) return number.format(historyTotalCount);
    return '—';
  })();
  const totalUnitText = (() => {
    if (usageUnavailable) return null;
    if (metricMode === 'size') return sizeTotalParts ? sizeTotalParts.unit : null;
    if (historyTotalCount !== null) {
      return t(historyTotalCount === 1 ? 'storageItemUnitOne' : 'storageItemUnit');
    }
    return null;
  })();
  const toggleModeLabel = t(metricMode === 'count' ? 'storageSwitchToSize' : 'storageSwitchToCount');

  function formatCount(count: number) {
    return count === 1 ? t('storageItemCountOne') : t('storageItemCount').replace('{count}', number.format(count));
  }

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
          <div className="storage-usage-card" data-metric-mode={metricMode}>
            <div className="storage-usage-header">
              <div className="storage-usage-summary">
                <span
                  className="storage-usage-total"
                  data-state={usageUnavailable ? 'unavailable' : undefined}
                  aria-live="polite"
                >
                  {totalDisplayText}
                </span>
                {totalUnitText && <span className="storage-usage-unit">{totalUnitText}</span>}
              </div>
              <button
                type="button"
                className="storage-usage-mode-toggle"
                disabled={usageUnavailable || !breakdown}
                aria-pressed={metricMode === 'size'}
                onClick={() => setMetricMode((current) => (current === 'count' ? 'size' : 'count'))}
              >
                {toggleModeLabel}
              </button>
            </div>
            <div className="storage-usage-bar" aria-hidden="true">
              {barSegments.map((segment) => (
                <span
                  key={segment.kind}
                  className="storage-usage-segment"
                  data-kind={segment.kind}
                  style={{ flexGrow: segment.weight }}
                />
              ))}
            </div>
            <div className="storage-usage-grid">
              {displayRows.map((row) => {
                const rowLabel = t(row.labelKey);
                const metricValue = metricMode === 'size' ? row.bytes : row.count;
                const isZero = metricValue === 0;
                const formattedValue = metricValue === null
                  ? '—'
                  : metricMode === 'size'
                    ? storageSize(metricValue, locale)
                    : number.format(metricValue);
                return <div className="storage-usage-row" key={row.kind} data-storage-kind={row.kind}>
                  <span className="storage-usage-kind">
                    <span className="storage-usage-dot" data-kind={row.kind} aria-hidden="true" />
                    <span className="storage-usage-kind-label">{rowLabel}</span>
                  </span>
                  <span className="storage-usage-count" data-zero={isZero ? 'true' : undefined}>
                    {formattedValue}
                  </span>
                </div>;
              })}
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

    {cleanup && cleanupDialog && <SettingsDialog role="alertdialog" destructive className="settings-cleanup-dialog" loading={busy} loadingLabel={t('working')}
      title={cleanupDialog.title} icon={<Trash2 aria-hidden="true" />} description={cleanupDialog.description}
      onClose={close}>
      <div className="settings-dialog-actions">
        <button type="button" data-dialog-action="cancel" data-initial-focus className="settings-action" aria-disabled={busy || undefined} onClick={close}>
          {t('clipboardCancel')}
        </button>
        <button
          type="button"
          data-dialog-action="confirm"
          className="settings-action clipboard-confirm-action"
          aria-disabled={busy || undefined}
          onClick={confirm}
        >
          {cleanupDialog.confirmLabel}
        </button>
      </div>
    </SettingsDialog>}
  </>;
}
