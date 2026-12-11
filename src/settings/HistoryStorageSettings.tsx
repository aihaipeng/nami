import { useEffect, useId, useRef, useState, type CSSProperties, type KeyboardEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  FolderOpen,
  FolderSync,
  RotateCcw,
  Trash2,
} from 'lucide-react';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import { bookmarkColorVar } from '../shared/bookmarks';
import type { MessageKey, Translate } from '../shared/i18n';
import { SearchableDropdown } from '../shared/SearchableDropdown';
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
};
type CategoryUsage = { bytes: number; count: number };
type DetailedTextBreakdown = {
  plainText: CategoryUsage;
  link: CategoryUsage;
  email: CategoryUsage;
  color: CategoryUsage;
};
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
  detailed?: DetailedTextBreakdown;
  status?: StatusStorageBreakdown;
};
type StorageUpdate = { bytes: number; breakdown?: StorageBreakdown; cacheBytes?: number };
type Storage = Policy & StorageUpdate;
type StorageUpdatePayload = number | StorageUpdate;
type Preview = { count: number; token: string };
type StorageViewMode = 'overview' | 'detailed' | 'status';
type StorageRowKind =
  | 'text'
  | 'plainText'
  | 'image'
  | 'files'
  | 'link'
  | 'email'
  | 'color'
  | 'ordinary'
  | 'bookmarked'
  | 'pinned';
type StorageCleanupTarget =
  | 'all'
  | 'text'
  | 'plainText'
  | 'image'
  | 'files'
  | 'link'
  | 'email'
  | 'color'
  | 'ordinary'
  | 'pinned'
  | 'bookmarks';
type BookmarkStorageBucket = {
  id: string | null;
  name: string;
  color: string | null;
  count: number;
  bytes: number;
};
type StorageCleanupPreview = {
  token: string;
  count: number;
  bytes: number;
  protectedCount: number;
  protectedBytes: number;
  bookmarks?: BookmarkStorageBucket[];
};
type CleanupDialogState =
  | { mode: 'policy'; count: number; token: string; policy: Policy; resetSection?: 'storageRetention' }
  | { mode: 'cache'; cacheBytes: number }
  | { mode: 'target'; target: StorageCleanupTarget; label: string; preview: StorageCleanupPreview; fromTotal?: boolean };
type StorageDisplayRow = {
  kind: StorageRowKind;
  labelKey: MessageKey;
  helpKey: MessageKey;
  target: StorageCleanupTarget;
  count: number | null;
  bytes: number | null;
  barBytes: number | null;
};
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
  deletedGroups?: number;
};

const ZERO_USAGE: CategoryUsage = { bytes: 0, count: 0 };
const UNGROUPED_BOOKMARK_KEY = '__ungrouped__';

function bookmarkBucketKey(id: string | null): string {
  return id ?? UNGROUPED_BOOKMARK_KEY;
}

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
  if ((result.deletedGroups ?? 0) > 0) {
    const groups = result.deletedGroups ?? 0;
    const key = groups === 1 ? 'storageManualCleanedGroupsOne' : 'storageManualCleanedGroups';
    return t(key).replace('{count}', number.format(groups));
  }
  return null;
}

const MAX_STORAGE_MB = 100_000;
const DEFAULT_HISTORY_POLICY: Policy = { limit: 500 };
const STORAGE_AUTO_REFRESH_INTERVAL_MS = 5 * 60 * 1000;
const STORAGE_FOCUS_REFRESH_COOLDOWN_MS = 1000;

function buildStorageRows(
  view: StorageViewMode,
  storage: Storage | undefined,
): StorageDisplayRow[] {
  const breakdown = storage?.breakdown;
  if (view === 'detailed') {
    const detailed = breakdown?.detailed;
    const plainText = detailed?.plainText ?? breakdown?.text;
    const link = detailed?.link ?? (breakdown ? ZERO_USAGE : undefined);
    const email = detailed?.email ?? (breakdown ? ZERO_USAGE : undefined);
    const color = detailed?.color ?? (breakdown ? ZERO_USAGE : undefined);
    return [
      { kind: 'plainText', labelKey: 'clipboardPlainText', helpKey: 'storageBreakdownPlainTextHelp', target: 'plainText', count: plainText?.count ?? null, bytes: plainText?.bytes ?? null, barBytes: plainText?.bytes ?? null },
      { kind: 'image', labelKey: 'clipboardImages', helpKey: 'storageBreakdownImageHelp', target: 'image', count: breakdown?.image.count ?? null, bytes: breakdown?.image.bytes ?? null, barBytes: breakdown?.image.bytes ?? null },
      { kind: 'files', labelKey: 'clipboardFiles', helpKey: 'storageBreakdownFilesHelp', target: 'files', count: breakdown?.files.count ?? null, bytes: breakdown?.files.bytes ?? null, barBytes: breakdown?.files.bytes ?? null },
      { kind: 'link', labelKey: 'clipboardLinks', helpKey: 'storageBreakdownLinkHelp', target: 'link', count: link?.count ?? null, bytes: link?.bytes ?? null, barBytes: link?.bytes ?? null },
      { kind: 'email', labelKey: 'clipboardEmails', helpKey: 'storageBreakdownEmailHelp', target: 'email', count: email?.count ?? null, bytes: email?.bytes ?? null, barBytes: email?.bytes ?? null },
      { kind: 'color', labelKey: 'clipboardColors', helpKey: 'storageBreakdownColorHelp', target: 'color', count: color?.count ?? null, bytes: color?.bytes ?? null, barBytes: color?.bytes ?? null },
    ];
  }
  if (view === 'status') {
    const status = breakdown?.status;
    const ordinary = status?.ordinary ?? (breakdown ? ZERO_USAGE : undefined);
    const bookmarked = status?.bookmarked ?? (breakdown ? ZERO_USAGE : undefined);
    const pinned = status?.pinned ?? (breakdown ? ZERO_USAGE : undefined);
    const overlapBytes = status?.pinnedBookmarked?.bytes ?? 0;
    const bookmarkedExclusiveBytes = bookmarked ? Math.max(0, bookmarked.bytes - overlapBytes) : null;
    return [
      { kind: 'ordinary', labelKey: 'clipboardCleanupOrdinary', helpKey: 'storageBreakdownOrdinaryHelp', target: 'ordinary', count: ordinary?.count ?? null, bytes: ordinary?.bytes ?? null, barBytes: ordinary?.bytes ?? null },
      { kind: 'bookmarked', labelKey: 'clipboardCleanupFavorites', helpKey: 'storageBreakdownBookmarksHelp', target: 'bookmarks', count: bookmarked?.count ?? null, bytes: bookmarked?.bytes ?? null, barBytes: bookmarkedExclusiveBytes },
      { kind: 'pinned', labelKey: 'clipboardCleanupPinned', helpKey: 'storageBreakdownPinnedHelp', target: 'pinned', count: pinned?.count ?? null, bytes: pinned?.bytes ?? null, barBytes: pinned?.bytes ?? null },
    ];
  }
  return [
    { kind: 'text', labelKey: 'text', helpKey: 'storageBreakdownTextHelp', target: 'text', count: breakdown?.text.count ?? null, bytes: breakdown?.text.bytes ?? null, barBytes: breakdown?.text.bytes ?? null },
    { kind: 'image', labelKey: 'clipboardImages', helpKey: 'storageBreakdownImageHelp', target: 'image', count: breakdown?.image.count ?? null, bytes: breakdown?.image.bytes ?? null, barBytes: breakdown?.image.bytes ?? null },
    { kind: 'files', labelKey: 'clipboardFiles', helpKey: 'storageBreakdownFilesHelp', target: 'files', count: breakdown?.files.count ?? null, bytes: breakdown?.files.bytes ?? null, barBytes: breakdown?.files.bytes ?? null },
  ];
}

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

type CleanupDialogMeta = {
  title: string;
  description?: string;
  confirmLabel: string;
  destructive: boolean;
  empty: boolean;
};

function describeCleanupDialog(
  cleanup: CleanupDialogState,
  locale: string,
  number: Intl.NumberFormat,
  t: Translate,
): CleanupDialogMeta {
  if (cleanup.mode === 'policy') {
    const countText = number.format(cleanup.count);
    const title = cleanup.resetSection === 'storageRetention'
      ? t('storageResetRetentionHeading')
      : t('clipboardHistoryPolicyHeading');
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
  const { target, label, preview, fromTotal } = cleanup;
  const empty = target === 'bookmarks'
    ? (preview.bookmarks ?? []).length === 0
    : preview.count === 0;
  const confirmLabel = t('clipboardCleanupClear');
  if (target === 'bookmarks') {
    return {
      title: t('storageClearBookmarksHeading'),
      description: empty ? t('storageClearTargetEmpty') : t('storageClearBookmarksDescription'),
      confirmLabel,
      destructive: true,
      empty,
    };
  }
  const formatCountAndSize = (oneKey: MessageKey, manyKey: MessageKey) => (
    t(preview.count === 1 ? oneKey : manyKey)
      .replace('{count}', number.format(preview.count))
      .replace('{size}', storageSize(preview.bytes, locale))
  );
  if (target === 'all') {
    return {
      title: t('storageClearAllStatusHeading'),
      description: empty
        ? t('storageClearTargetEmpty')
        : formatCountAndSize('storageClearAllStatusDescriptionOne', 'storageClearAllStatusDescription'),
      confirmLabel,
      destructive: true,
      empty,
    };
  }
  if (target === 'pinned') {
    return {
      title: t('storageClearTargetHeading').replace('{label}', label),
      description: empty
        ? t('storageClearTargetEmpty')
        : formatCountAndSize('storageClearPinnedDescriptionOne', 'storageClearPinnedDescription'),
      confirmLabel,
      destructive: true,
      empty,
    };
  }
  const title = fromTotal
    ? t('storageClearAllHistoryHeading')
    : t('storageClearTargetHeading').replace('{label}', label);
  let description: string;
  if (preview.count === 0 && (preview.protectedCount > 0 || fromTotal)) {
    description = t('storageClearTargetProtectedOnlyDescription');
  } else if (empty) {
    description = t('storageClearTargetEmpty');
  } else {
    description = formatCountAndSize('storageClearTargetDescriptionOne', 'storageClearTargetDescription');
  }
  return { title, description, confirmLabel, destructive: true, empty };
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
  const [storageView, setStorageView] = useState<StorageViewMode>('overview');
  const [viewMenuOpen, setViewMenuOpen] = useState(false);
  const [storageVersion, setStorageVersion] = useState(0);
  const [locationVersion, setLocationVersion] = useState(0);
  const [limitDraft, setLimitDraft] = useState<string | null>(null);
  const [ageDraft, setAgeDraft] = useState<string | null>(null);
  const [storageLimitDraft, setStorageLimitDraft] = useState<string | null>(null);
  const [draftRevision, setDraftRevision] = useState(0);
  const [cleanup, setCleanup] = useState<CleanupDialogState>();
  const [resetDirConfirmOpen, setResetDirConfirmOpen] = useState(false);
  const [deleteBookmarkGroups, setDeleteBookmarkGroups] = useState(false);
  const [selectedBookmarks, setSelectedBookmarks] = useState<string[]>([]);
  const pending = useRef(false);
  const mounted = useRef(false);
  const storageRequestSeq = useRef(0);
  const storageFetching = useRef(false);
  const lastStorageCompletedAt = useRef(0);
  const locationRequestSeq = useRef(0);
  const latestStorageEventSeq = useRef(0);
  const latestStorageEvent = useRef<StorageUpdate | null>(null);
  const policyAutoSaveTimer = useRef<number | null>(null);
  const resetRetentionButton = useRef<HTMLButtonElement>(null);
  const clickingResetRetention = useRef(false);
  const clickingRowCleanup = useRef(false);
  const activityRef = useRef(activity);
  activityRef.current = activity;
  const inFlightPolicy = useRef<Promise<'ok' | 'blocked'> | null>(null);

  const currentLimit = storage?.limit ?? 500;
  const currentAge = storage?.maxAgeDays ?? 0;
  const currentStorageMb = storage?.maxStorageMb ?? 0;

  const { parsed: parsedLimit, valid: limitValid, invalid: limitInvalid } = parseNumberInRange(limitDraft, 0, 1_000_000);
  const canSaveLimit = limitValid && parsedLimit !== currentLimit;

  const { parsed: parsedAge, valid: ageValid, invalid: ageInvalid } = parseNumberInRange(ageDraft, 0, 3650);
  const canSaveAge = ageValid && parsedAge !== currentAge;

  const { parsed: parsedStorageMb, valid: storageMbValid, invalid: storageMbInvalid } = parseNumberInRange(storageLimitDraft, 0, MAX_STORAGE_MB);
  const canSaveStorageMb = storageMbValid && parsedStorageMb !== currentStorageMb;

  const hasInvalidDraft = limitInvalid || ageInvalid || storageMbInvalid;
  const hasValidPolicyChange = canSaveLimit || canSaveAge || canSaveStorageMb;
  const savedRetentionIsDefault = currentLimit === DEFAULT_HISTORY_POLICY.limit
    && currentAge === 0
    && currentStorageMb === 0;
  const isDefaultRetention = savedRetentionIsDefault && !hasInvalidDraft && !hasValidPolicyChange;

  function clearPolicyAutoSave() {
    if (policyAutoSaveTimer.current !== null) {
      window.clearTimeout(policyAutoSaveTimer.current);
      policyAutoSaveTimer.current = null;
    }
  }

  const number = new Intl.NumberFormat(locale);
  const displayRows = buildStorageRows(storageView, storage);
  const breakdown = storage?.breakdown;
  const historyTotalCount = breakdown
    ? breakdown.text.count + breakdown.image.count + breakdown.files.count
    : null;
  const historyTotalBytes = breakdown
    ? breakdown.text.bytes + breakdown.image.bytes + breakdown.files.bytes
    : (storage ? storage.bytes : null);
  const cacheBytes = storage ? (storage.cacheBytes ?? 0) : null;
  const barTotal = displayRows.reduce((sum, row) => sum + (row.barBytes ?? 0), 0);
  const viewItems = [
    { code: 'overview', name: t('storageViewOverview') },
    { code: 'detailed', name: t('storageViewDetailed') },
    { code: 'status', name: t('storageViewStatus') },
  ] as const;
  const restoredFieldOnBlur = useRef<'age' | 'limit' | 'storage' | null>(null);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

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
        lastStorageCompletedAt.current = Date.now();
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
  const reloadLocation = () => setLocationVersion((value) => value + 1);

  useEffect(() => {
    if (!available) return;
    return requestStorageInfoRef.current();
  }, [available, storageVersion]);

  useEffect(() => {
    if (!available) return;
    const refreshSilently = (respectCooldown: boolean) => {
      if (document.hidden || storageFetching.current || storageTasks.hasHeavyTask()) return;
      if (respectCooldown && Date.now() - lastStorageCompletedAt.current < STORAGE_FOCUS_REFRESH_COOLDOWN_MS) {
        return;
      }
      requestStorageInfoRef.current({ silent: true });
    };
    const onFocus = () => refreshSilently(true);
    const onVisibilityChange = () => {
      if (!document.hidden) refreshSilently(true);
    };
    window.addEventListener('focus', onFocus);
    document.addEventListener('visibilitychange', onVisibilityChange);
    const timer = window.setInterval(() => refreshSilently(false), STORAGE_AUTO_REFRESH_INTERVAL_MS);
    return () => {
      window.removeEventListener('focus', onFocus);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      window.clearInterval(timer);
    };
  }, [available, storageTasks]);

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

  function buildPolicy(overrides: Partial<{ limit: number; maxAgeDays: number; maxStorageMb: number }>): Policy {
    const nextLimit = overrides.limit ?? currentLimit;
    const nextAge = overrides.maxAgeDays ?? currentAge;
    const nextStorageMb = overrides.maxStorageMb ?? (storage?.maxStorageMb ?? 0);
    return {
      limit: nextLimit,
      ...(nextAge > 0 ? { maxAgeDays: nextAge } : {}),
      ...(nextStorageMb > 0 ? { maxStorageMb: nextStorageMb } : {}),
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
  }

  function setCleanupDialog(next?: CleanupDialogState) {
    setDeleteBookmarkGroups(false);
    setSelectedBookmarks([]);
    setCleanup(next);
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
    if (dialog.resetSection === 'storageRetention') {
      await invoke('settings_section_reset', {
        section: 'storageRetention',
        cleanupToken: dialog.token,
      });
      toast.success(t('clipboardRetentionUpdated'));
      if (!mounted.current) return;
      clearPolicyAutoSave();
      applyPolicyToStorage(DEFAULT_HISTORY_POLICY);
      reload();
      return;
    }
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
    const bookmarkIds = dialog.target === 'bookmarks'
      ? (dialog.preview.bookmarks ?? [])
        .filter((item) => selectedBookmarks.includes(bookmarkBucketKey(item.id)))
        .map((item) => item.id)
      : undefined;
    const canDeleteGroups = dialog.target === 'bookmarks' || dialog.target === 'all';
    const result = await invoke<CleanupApplyResult>('records_storage_cleanup_apply', {
      target: dialog.target,
      ...(canDeleteGroups && deleteBookmarkGroups ? { deleteGroups: true } : {}),
      ...(bookmarkIds ? { bookmarkIds } : {}),
      token: dialog.preview.token,
    });
    notifyCleanupResult(result, false);
    if (mounted.current) reload();
  }

  function buildMergedPolicy(ignoreInvalidField?: 'age' | 'limit' | 'storage' | null): Policy | null {
    if (!available || !storage || cleanup || busy) return null;
    const effectiveAgeInvalid = ignoreInvalidField !== 'age' && ageInvalid;
    const effectiveLimitInvalid = ignoreInvalidField !== 'limit' && limitInvalid;
    const effectiveStorageInvalid = ignoreInvalidField !== 'storage' && storageMbInvalid;
    if (effectiveAgeInvalid || effectiveLimitInvalid || effectiveStorageInvalid) return null;
    const effectiveCanSaveLimit = ignoreInvalidField !== 'limit' && canSaveLimit;
    const effectiveCanSaveAge = ignoreInvalidField !== 'age' && canSaveAge;
    const effectiveCanSaveStorage = ignoreInvalidField !== 'storage' && canSaveStorageMb;
    if (!effectiveCanSaveLimit && !effectiveCanSaveAge && !effectiveCanSaveStorage) return null;
    return buildPolicy({
      ...(effectiveCanSaveLimit ? { limit: parsedLimit } : {}),
      ...(effectiveCanSaveAge ? { maxAgeDays: parsedAge } : {}),
      ...(effectiveCanSaveStorage ? { maxStorageMb: parsedStorageMb } : {}),
    });
  }

  function previewPolicy(policy: Policy): Promise<'ok' | 'blocked'> {
    clearPolicyAutoSave();
    if (!available || cleanup) return Promise.resolve('ok');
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
    }, true).then(() => outcome);
    inFlightPolicy.current = task;
    void task.finally(() => {
      if (inFlightPolicy.current === task) inFlightPolicy.current = null;
    });
    return task;
  }

  function openCacheCleanup() {
    clearPolicyAutoSave();
    if (!available || !storage || cleanup || pending.current || storageTasks.hasHeavyTask()) return;
    clearPolicyDrafts();
    const bytes = storage.cacheBytes ?? 0;
    if (bytes <= 0) return;
    setCleanupDialog({ mode: 'cache', cacheBytes: bytes });
  }

  function openTargetCleanup(target: StorageCleanupTarget, label: string, fromTotal = false) {
    clearPolicyAutoSave();
    if (!available || cleanup || pending.current || storageTasks.hasHeavyTask()) return;
    clearPolicyDrafts();
    void perform('preview-manual', async () => {
      const result = await invoke<StorageCleanupPreview>('records_storage_cleanup_preview', { target });
      if (!mounted.current) return;
      setCleanupDialog({ mode: 'target', target, label, preview: result, fromTotal });
    });
  }

  function openRowCleanup(row: StorageDisplayRow) {
    openTargetCleanup(row.target, t(row.labelKey), false);
  }

  function openTotalCleanup() {
    if ((historyTotalCount ?? 0) <= 0) return;
    const target: StorageCleanupTarget = storageView === 'status' ? 'all' : 'ordinary';
    openTargetCleanup(target, t('storageHistoryHeading'), true);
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
          setCleanupDialog({
            mode: 'policy',
            count: result.count,
            token: result.token,
            policy: DEFAULT_HISTORY_POLICY,
            resetSection: 'storageRetention',
          });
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
    if (nextPolicy) void previewPolicy(nextPolicy);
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
    return previewPolicy(nextPolicy);
  };
  useEffect(() => registerSettingsFlush(() => policyFlushRef.current()), []);

  function close() {
    if (pending.current) return;
    clearPolicyAutoSave();
    if (cleanup?.mode === 'policy') {
      clearPolicyDrafts();
    }
    setCleanupDialog(undefined);
  }

  const hasCustomBookmarkGroups = cleanup?.mode === 'target'
    && (cleanup.target === 'bookmarks' || cleanup.target === 'all')
    && (cleanup.preview.bookmarks ?? []).some((item) => item.id !== null);

  const selectedBookmarkStats = cleanup?.mode === 'target' && cleanup.target === 'bookmarks'
    ? (cleanup.preview.bookmarks ?? []).reduce(
      (acc, item) => {
        if (!selectedBookmarks.includes(bookmarkBucketKey(item.id))) return acc;
        return {
          records: acc.records + item.count,
          customGroups: acc.customGroups + (item.id !== null ? 1 : 0),
        };
      },
      { records: 0, customGroups: 0 },
    )
    : { records: 0, customGroups: 0 };

  const canConfirmCleanup = (() => {
    if (!cleanup) return false;
    if (cleanup.mode === 'policy') return true;
    if (cleanup.mode === 'cache') return cleanup.cacheBytes > 0;
    if (cleanup.target === 'bookmarks') {
      return selectedBookmarkStats.records > 0
        || (deleteBookmarkGroups && selectedBookmarkStats.customGroups > 0);
    }
    return cleanup.preview.count > 0;
  })();

  function confirm() {
    if (!cleanup || !canConfirmCleanup) return;
    const isPolicy = cleanup.mode === 'policy';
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
    }, isPolicy);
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
    if (next) previewPolicy(next);
  }

  function makePolicyProps(
    fieldKey: 'age' | 'limit' | 'storage',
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

  const cleanupDialog = cleanup ? describeCleanupDialog(cleanup, locale, number, t) : null;
  const totalDisplayText = (() => {
    if (storageUnavailable || storageError) return t('clipboardStorageUnavailable');
    if (historyTotalBytes !== null) return storageSize(historyTotalBytes, locale);
    return '—';
  })();

  function renderCleanupTrigger(actionLabel: string, disabled: boolean, onTrigger: () => void) {
    return <button
      type="button"
      className="storage-usage-delete"
      aria-label={actionLabel}
      title={actionLabel}
      aria-haspopup="dialog"
      disabled={disabled}
      onMouseDown={() => {
        clickingRowCleanup.current = true;
        requestAnimationFrame(() => { clickingRowCleanup.current = false; });
      }}
      onClick={(event) => {
        clickingRowCleanup.current = false;
        if (event.detail > 0) event.currentTarget.blur();
        onTrigger();
      }}
    >
      <Trash2 aria-hidden="true" />
    </button>;
  }

  return <div className="settings-sections">
    <section aria-labelledby="clipboard-storage-usage-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-storage-usage-heading">{t('storageHistoryHeading')}</h2>
        <SearchableDropdown
          id={`${id}-storage-view`}
          label={t('storageViewLabel')}
          value={storageView}
          items={viewItems}
          open={viewMenuOpen}
          onOpenChange={setViewMenuOpen}
          onChange={(value) => {
            setStorageView(value as StorageViewMode);
            if (available && !storageTasks.hasHeavyTask()) {
              requestStorageInfo({ silent: true });
            }
          }}
          t={t}
          side="bottom"
          align="end"
          searchable={false}
          settings
          menuWidth={140}
        />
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
              </div>
              <div className="storage-usage-meta">
                {historyTotalCount !== null && <span className="storage-usage-count storage-usage-total-count">{formatCount(historyTotalCount)}</span>}
                <span className="storage-usage-total" aria-live="polite">{totalDisplayText}</span>
                {renderCleanupTrigger(
                  t('storageRowCleanupAction').replace('{label}', t('storageHistoryHeading')),
                  !available || !storage || (historyTotalCount ?? 0) <= 0 || heavyBusy || busy,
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
              <p className="settings-field-subtitle">{t(row.helpKey)}</p>
            </div>
            <div className="storage-usage-meta">
              {row.count !== null && <span className="storage-usage-count">{formatCount(row.count)}</span>}
              <span className="storage-usage-size">{row.bytes !== null ? storageSize(row.bytes, locale) : '—'}</span>
              {renderCleanupTrigger(
                deleteLabel,
                !available || !storage || rowEmpty || heavyBusy || busy,
                () => openRowCleanup(row),
              )}
            </div>
          </div>;
        })}
        {available && storageError && !storageUnavailable && <div className="settings-field" role="alert">
          <span className="settings-field-content settings-error">{t('nativeError')}</span>
          <button type="button" className="settings-action" onClick={reload}>{t('retry')}</button>
        </div>}
      </div>
    </section>

    <section aria-labelledby="clipboard-storage-cache-heading">
      <div className="settings-section-heading">
        <h2 id="clipboard-storage-cache-heading">{t('storageCache')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="storage.cache">
          <div className="settings-field storage-usage-row" data-storage-kind="cache">
            <div className="settings-field-main">
              <span className="settings-field-content">{t('storageCacheRowLabel')}</span>
              <p className="settings-field-subtitle">{t('storageBreakdownCacheHelp')}</p>
            </div>
            <div className="storage-usage-meta">
              <span className="storage-usage-size">{cacheBytes !== null ? storageSize(cacheBytes, locale) : '—'}</span>
              {renderCleanupTrigger(
                t('storageRowCleanupAction').replace('{label}', t('storageCache')),
                !available || !storage || (cacheBytes ?? 0) <= 0 || heavyBusy || busy,
                openCacheCleanup,
              )}
            </div>
          </div>
        </div>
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
      <p className="settings-section-subtitle">{t('clipboardHistoryStorageDescription')}</p>
      <div className="settings-group" onBlur={(event) => {
        const restoredField = restoredFieldOnBlur.current;
        restoredFieldOnBlur.current = null;
        if (!available || !storage || cleanup || busy || heavyBusy) return;
        const next = event.relatedTarget as Node | null;
        if (
          clickingRowCleanup.current
          || clickingResetRetention.current
          || (next && (
            event.currentTarget.contains(next)
            || next === resetRetentionButton.current
          ))
        ) return;
        const nextPolicy = buildMergedPolicy(restoredField);
        if (nextPolicy) previewPolicy(nextPolicy);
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

    {cleanup && cleanupDialog && <SettingsDialog role="alertdialog" destructive={cleanupDialog.destructive} className="settings-cleanup-dialog" loading={busy} loadingLabel={t('working')}
      title={cleanupDialog.title} description={cleanupDialog.description}
      onClose={close} onConfirm={confirm}>
      <form onSubmit={(event) => { event.preventDefault(); confirm(); }}>
        {cleanup.mode === 'target' && cleanup.target === 'bookmarks' && !cleanupDialog.empty && cleanup.preview.bookmarks && (
          <fieldset className="clipboard-cleanup-categories" aria-label={t('clipboardCleanupFavorites')} disabled={busy}>
            {cleanup.preview.bookmarks.map((item) => {
              const key = bookmarkBucketKey(item.id);
              const checked = selectedBookmarks.includes(key);
              const disabled = item.count === 0 && !(deleteBookmarkGroups && item.id !== null);
              const name = item.id === null ? t('storageClearBookmarksDefaultGroup') : item.name;
              return <label className="clipboard-cleanup-category" key={key}>
                <input
                  type="checkbox"
                  className="settings-check"
                  checked={checked}
                  disabled={disabled}
                  onChange={(event) => {
                    event.currentTarget.focus({ preventScroll: true });
                    setSelectedBookmarks((current) => (
                      event.target.checked
                        ? [...current, key]
                        : current.filter((existing) => existing !== key)
                    ));
                  }}
                />
                <span
                  className="storage-cleanup-bookmark-dot"
                  style={item.color ? ({ background: bookmarkColorVar(item.color) } as CSSProperties) : undefined}
                  aria-hidden="true"
                />
                <span className="storage-cleanup-bookmark-name">{name}</span>
                <span className="storage-cleanup-bookmark-count">{formatCount(item.count)}</span>
                <span className="storage-cleanup-bookmark-size">{storageSize(item.bytes, locale)}</span>
              </label>;
            })}
          </fieldset>
        )}
        {hasCustomBookmarkGroups && !cleanupDialog.empty && (
          <label className="storage-cleanup-protected-option">
            <input
              type="checkbox"
              className="settings-check"
              checked={deleteBookmarkGroups}
              disabled={busy}
              onChange={(event) => {
                const next = event.target.checked;
                event.currentTarget.focus({ preventScroll: true });
                setDeleteBookmarkGroups(next);
                if (!next && cleanup?.mode === 'target' && cleanup.target === 'bookmarks') {
                  const emptyKeys = new Set(
                    (cleanup.preview.bookmarks ?? [])
                      .filter((item) => item.count === 0)
                      .map((item) => bookmarkBucketKey(item.id)),
                  );
                  setSelectedBookmarks((current) => current.filter((key) => !emptyKeys.has(key)));
                }
              }}
            />
            <span>{t('storageClearBookmarksDeleteGroups')}</span>
          </label>
        )}
        <div className="settings-dialog-actions">
          <button type="button" data-dialog-action="cancel" data-initial-focus={!(cleanup.mode === 'target' && cleanup.target === 'bookmarks' && !cleanupDialog.empty) ? true : undefined} className="settings-action" aria-keyshortcuts="Escape" aria-disabled={busy || undefined} onClick={close}>
            {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
          </button>
          {!cleanupDialog.empty && <button type="submit" className="settings-action clipboard-confirm-action" aria-keyshortcuts="Enter" disabled={!canConfirmCleanup} aria-disabled={busy || undefined}>
            {cleanupDialog.confirmLabel}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
          </button>}
        </div>
      </form>
    </SettingsDialog>}
  </div>;
}
