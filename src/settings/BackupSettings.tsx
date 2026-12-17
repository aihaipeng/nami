import { useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { AlertTriangle, Download, FolderOpen, Lock, Upload } from 'lucide-react';
import type { ActivityTracker } from '../shared/ActivityBeam';
import type { MessageKey, Translate } from '../shared/i18n';
import { SettingsDialog } from './SettingsDialog';
import { SettingsField } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import { errorCode } from './ShortcutCapture';
import { type StorageLocationInfo, useStorageLocationInfo } from './storageLocation';
import { useStorageTaskSnapshot } from './storageTaskState';

interface BackupSummary {
  exportedAt: string;
  clipboardCount: number;
  imageCount: number;
  fileSize: number;
}

interface BackupImportPreview {
  token: string;
  fileName: string;
  encrypted?: boolean;
  summary: BackupSummary | null;
}

interface BackupImportReport {
  mode: 'merge' | 'replace';
  importedClipboard: number;
  skippedClipboard: number;
  restoredImages: number;
}

function backupErrorCode(error: unknown) {
  if (typeof error === 'string') return error;
  if (error instanceof Error) return error.message;
  return '';
}

function errorKey(error: unknown, fallback: 'backupExportFailed' | 'backupImportFailed'): MessageKey {
  const code = backupErrorCode(error);
  if (code === 'backup_wrong_password') return 'backupWrongPassword';
  if (code === 'backup_password_required') return 'backupPasswordRequired';
  if (code === 'backup_invalid') return 'backupInvalid';
  if (code === 'backup_unsupported_version') return 'backupUnsupportedVersion';
  if (code === 'backup_token_expired') return 'backupTokenExpired';
  if (code === 'backup_inside_data_dir') return 'backupInsideDataDir';
  if (code === 'backup_changed') return 'backupChanged';
  return fallback;
}

function migrationErrorKey(error: unknown): MessageKey {
  const code = errorCode(error);
  if (code === 'storage_dir_same') return 'storageDirSame';
  if (code === 'storage_dir_nested') return 'storageDirNested';
  if (code === 'storage_dir_not_empty') return 'storageDirNotEmpty';
  if (code === 'storage_dir_unwritable') return 'storageDirUnwritable';
  if (code === 'storage_dir_invalid') return 'storageDirInvalid';
  return 'storageDirMigrateFailed';
}

export function BackupSettings({
  t,
  locale = 'en',
  available,
  storageUnavailable = false,
  locationsAvailable = false,
  locationsWritable = locationsAvailable,
  activity,
  onImported,
}: {
  t: Translate;
  locale?: string;
  available: boolean;
  storageUnavailable?: boolean;
  locationsAvailable?: boolean;
  locationsWritable?: boolean;
  activity?: ActivityTracker;
  onImported?: () => void;
}) {
  const toast = useSettingsToast();
  const id = useId();
  const {
    location,
    setLocation,
    locationError,
    setLocationError,
    reloadLocation,
    locationBusy,
    openDirectory,
    storageTasks,
  } = useStorageLocationInfo(locationsAvailable, t);
  const taskState = useStorageTaskSnapshot(storageTasks);
  const busy = taskState.backupBusy;
  const heavyBusy = storageTasks.hasHeavyTask();
  const importButton = useRef<HTMLButtonElement>(null);
  const exportConfirmRef = useRef<HTMLInputElement>(null);
  const unlockPasswordRef = useRef<HTMLInputElement>(null);
  const mounted = useRef(false);
  const importing = busy === 'import-merge' || busy === 'import-replace';
  const [exportOpen, setExportOpen] = useState(false);
  const [exportPassword, setExportPassword] = useState('');
  const [exportConfirm, setExportConfirm] = useState('');
  const [exportInvalid, setExportInvalid] = useState(false);
  const [preview, setPreview] = useState<BackupImportPreview | null>(null);
  const [replaceConfirming, setReplaceConfirming] = useState(false);
  const [importPassword, setImportPassword] = useState('');
  const [unlockInvalid, setUnlockInvalid] = useState(false);
  const [resetDirConfirmOpen, setResetDirConfirmOpen] = useState(false);
  const number = new Intl.NumberFormat(locale);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  function formatCounts(clipboard: number, images: number, skipped = 0) {
    const itemsText = clipboard === 1
      ? t('backupItemCountOne')
      : t('backupItemCount').replace('{count}', number.format(clipboard));
    const imagesText = images === 1
      ? t('backupImageCountOne')
      : t('backupImageCount').replace('{count}', number.format(images));
    const parts = [itemsText, imagesText];
    if (skipped > 0) {
      parts.push(
        skipped === 1
          ? t('backupSkippedCountOne')
          : t('backupSkippedCount').replace('{count}', number.format(skipped)),
      );
    }
    return parts.join(' · ');
  }

  function formatExportedAt(iso: string): string | null {
    const timestamp = Date.parse(iso);
    if (!Number.isFinite(timestamp)) return null;
    try {
      const formatted = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(timestamp));
      return t('backupExportedAt').replace('{time}', formatted);
    } catch {
      return null;
    }
  }

  function closeExportDialog() {
    if (busy === 'export') return;
    setExportOpen(false);
    setExportPassword('');
    setExportConfirm('');
    setExportInvalid(false);
  }

  function resetImportDialog(restoreFocus = true) {
    setPreview(null);
    setReplaceConfirming(false);
    setImportPassword('');
    setUnlockInvalid(false);
    if (restoreFocus) {
      requestAnimationFrame(() => { importButton.current?.focus({ preventScroll: true }); });
    }
  }

  function closeImportDialog() {
    if (busy === 'unlock' || importing) return;
    resetImportDialog(true);
  }

  async function handleExportSubmit() {
    if (!available || storageTasks.hasHeavyTask()) return;
    if (exportPassword && exportPassword !== exportConfirm) {
      setExportInvalid(true);
      toast.error(t('backupPasswordMismatch'));
      exportConfirmRef.current?.focus({ preventScroll: true });
      exportConfirmRef.current?.select();
      return;
    }
    const password = exportPassword || undefined;
    storageTasks.setBackupBusy('export');
    setExportInvalid(false);
    activity?.(1);
    try {
      const summary = await invoke<BackupSummary | null>(
        'backup_export',
        password ? { password } : undefined,
      );
      if (summary) {
        if (mounted.current) {
          setExportOpen(false);
          setExportPassword('');
          setExportConfirm('');
        }
        toast.success(`${t('backupExported')}${password ? ` (${t('backupEncryptedBadge')})` : ''} · ${formatCounts(summary.clipboardCount, summary.imageCount)}`);
      }
    } catch (cause) {
      toast.error(t(errorKey(cause, 'backupExportFailed')));
    } finally {
      activity?.(-1);
      storageTasks.setBackupBusy(null);
    }
  }

  async function handleImportPick() {
    if (!available || storageTasks.hasHeavyTask()) return;
    storageTasks.setBackupBusy('pick');
    setUnlockInvalid(false);
    setReplaceConfirming(false);
    setImportPassword('');
    try {
      const picked = await invoke<BackupImportPreview | null>('backup_import_pick');
      if (mounted.current && picked) setPreview(picked);
    } catch (cause) {
      if (mounted.current) toast.error(t(errorKey(cause, 'backupImportFailed')));
    } finally {
      storageTasks.setBackupBusy(null);
    }
  }

  async function handleImportUnlock() {
    if (!preview || storageTasks.getSnapshot().backupBusy !== null) return;
    if (!importPassword) {
      setUnlockInvalid(true);
      toast.error(t('backupPasswordRequired'));
      unlockPasswordRef.current?.focus({ preventScroll: true });
      return;
    }
    const token = preview.token;
    storageTasks.setBackupBusy('unlock');
    setUnlockInvalid(false);
    activity?.(1);
    let refocusUnlock = false;
    try {
      const summary = await invoke<BackupSummary>('backup_import_unlock', { token, password: importPassword });
      if (mounted.current) {
        setPreview((current) => current && current.token === token ? { ...current, summary } : current);
      }
    } catch (cause) {
      const code = backupErrorCode(cause);
      if (code === 'backup_changed' || code === 'backup_token_expired') {
        if (mounted.current) {
          resetImportDialog(false);
          toast.error(t(errorKey(cause, 'backupImportFailed')));
        }
      } else if (mounted.current) {
        setUnlockInvalid(true);
        toast.error(t(errorKey(cause, 'backupImportFailed')));
        refocusUnlock = true;
      }
    } finally {
      activity?.(-1);
      storageTasks.setBackupBusy(null);
      if (mounted.current && refocusUnlock) {
        unlockPasswordRef.current?.focus({ preventScroll: true });
        unlockPasswordRef.current?.select();
      }
    }
  }

  async function handleImportApply(mode: 'merge' | 'replace') {
    if (!preview || !preview.summary || storageTasks.getSnapshot().backupBusy !== null) return;
    const token = preview.token;
    const password = preview.encrypted ? importPassword : undefined;
    storageTasks.setBackupBusy(mode === 'replace' ? 'import-replace' : 'import-merge');
    activity?.(1);
    try {
      const report = await invoke<BackupImportReport>('backup_import_apply', {
        token,
        mode,
        ...(password ? { password } : {}),
      });
      toast.success(`${t('backupImported')} · ${formatCounts(report.importedClipboard, report.restoredImages, mode === 'merge' ? report.skippedClipboard : 0)}`);
      if (mounted.current) {
        onImported?.();
        resetImportDialog(true);
      }
    } catch (cause) {
      const code = backupErrorCode(cause);
      toast.error(t(errorKey(cause, 'backupImportFailed')));
      if (mounted.current) {
        if (code === 'backup_changed' || code === 'backup_token_expired') {
          resetImportDialog(true);
        } else {
          setReplaceConfirming(false);
        }
      }
    } finally {
      activity?.(-1);
      storageTasks.setBackupBusy(null);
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
      }
    } catch (error) {
      toast.error(t(migrationErrorKey(error)));
      if (mounted.current) setResetDirConfirmOpen(false);
    } finally {
      activity?.(-1);
      storageTasks.setLocationBusy(null);
    }
  }

  const previewExportedLabel = preview?.summary ? formatExportedAt(preview.summary.exportedAt) : null;
  const previewDescription = preview
    ? [
        preview.fileName,
        preview.encrypted ? t('backupEncryptedBadge') : null,
        previewExportedLabel,
      ].filter(Boolean).join(' · ')
    : undefined;

  return <section aria-labelledby="settings-backup">
    <div className="settings-section-heading">
      <h2 id="settings-backup">{t('backupAndFoldersHeading')}</h2>
      {!available && !locationsAvailable && <span className="settings-badge">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</span>}
    </div>
    <div className="settings-card-stack">
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="storage.backup">
          <SettingsField label={t('backupLocalLabel')} subtitle={t('backupLocalDescription')} dimmed={!available}>
            <div className="settings-field-actions">
              <button type="button" className="settings-action" disabled={!available || heavyBusy} aria-disabled={heavyBusy || undefined} onClick={() => {
                if (!available || storageTasks.hasHeavyTask()) return;
                setExportPassword('');
                setExportConfirm('');
                setExportInvalid(false);
                setExportOpen(true);
              }}>
                {busy === 'export' ? t('backupExporting') : t('backupExport')}
              </button>
              <button ref={importButton} type="button" className="settings-action" disabled={!available || heavyBusy} aria-disabled={heavyBusy || undefined} onClick={() => void handleImportPick()}>
                {importing ? t('backupImporting') : t('backupImport')}
              </button>
            </div>
          </SettingsField>
        </div>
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
                <button
                  type="button"
                  className="settings-action clipboard-icon-button"
                  title={t('storageOpenFolder')}
                  aria-label={t('storageOpenFolder')}
                  disabled={!locationsAvailable || locationBusy !== null}
                  onClick={() => void openDirectory('openData', 'storage_open_data_dir')}
                >
                  <FolderOpen aria-hidden="true" />
                </button>
                <button
                  type="button"
                  className="settings-action"
                  disabled={!locationsWritable || locationBusy !== null || heavyBusy}
                  onClick={() => void handleChangeDataDir()}
                >
                  {t('storageChangeFolder')}
                </button>
                <button
                  type="button"
                  className="settings-action"
                  disabled={!locationsWritable || !location?.isCustomDataDir || locationBusy !== null || heavyBusy}
                  onClick={handleResetDataDir}
                >
                  {t('storageResetFolder')}
                </button>
              </div>
            </div>
          </div>
        </div>

        {locationError && <div className="settings-field" role="alert">
          <span className="settings-field-content settings-error">{t('nativeError')}</span>
          <button type="button" className="settings-action" onClick={reloadLocation}>{t('retry')}</button>
        </div>}
      </div>
    </div>

    {resetDirConfirmOpen && (() => {
      const resettingDataDir = locationBusy === 'resetData';
      const closeResetDirDialog = () => { if (!resettingDataDir) setResetDirConfirmOpen(false); };
      return <SettingsDialog
        role="alertdialog"
        destructive
        className="settings-cleanup-dialog"
        loading={resettingDataDir}
        loadingLabel={t('working')}
        title={t('storageResetFolderHeading')}
        icon={<AlertTriangle />}
        description={t('storageResetFolderDescription')}
        onClose={closeResetDirDialog}
        onConfirm={() => void executeResetDataDir()}
      >
        <div className="settings-dialog-actions">
          <button type="button" data-dialog-action="cancel" data-initial-focus className="settings-action" aria-keyshortcuts="Escape" aria-disabled={resettingDataDir || undefined} onClick={closeResetDirDialog}>
            {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
          </button>
          <button type="button" data-dialog-action="confirm" className="settings-action clipboard-confirm-action" aria-disabled={resettingDataDir || undefined} onClick={() => void executeResetDataDir()}>
            {t('storageResetFolderConfirm')}
          </button>
        </div>
      </SettingsDialog>;
    })()}

    {exportOpen && <SettingsDialog
      title={t('backupExportHeading')}
      icon={<Download />}
      onClose={closeExportDialog}
      onConfirm={() => void handleExportSubmit()}
      className="settings-backup-dialog"
      loading={busy === 'export'}
      loadingLabel={t('working')}
    >
      <form className="settings-backup-form" onSubmit={(event) => { event.preventDefault(); void handleExportSubmit(); }}>
        <label className="settings-backup-field" htmlFor={`${id}-export-password`}>
          <span>{t('backupPasswordLabel')}</span>
          <input
            id={`${id}-export-password`}
            type="password"
            data-initial-focus
            autoComplete="new-password"
            className="settings-text-input settings-backup-input"
            placeholder={t('backupPasswordOptionalPlaceholder')}
            value={exportPassword}
            readOnly={busy === 'export'}
            onChange={(event) => {
              const next = event.target.value;
              setExportPassword(next);
              if (!next) setExportConfirm('');
              setExportInvalid(false);
            }}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && exportPassword.length > 0 && exportConfirm.length === 0) {
                event.preventDefault();
                event.stopPropagation();
                exportConfirmRef.current?.focus({ preventScroll: true });
              }
            }}
          />
        </label>
        {exportPassword.length > 0 && <label className="settings-backup-field" htmlFor={`${id}-export-confirm`}>
          <span>{t('backupPasswordConfirmLabel')}</span>
          <input
            ref={exportConfirmRef}
            id={`${id}-export-confirm`}
            type="password"
            autoComplete="new-password"
            className="settings-text-input settings-backup-input"
            placeholder={t('backupPasswordConfirmPlaceholder')}
            value={exportConfirm}
            readOnly={busy === 'export'}
            aria-invalid={exportInvalid || undefined}
            onChange={(event) => { setExportConfirm(event.target.value); setExportInvalid(false); }}
          />
        </label>}
        <div className="settings-dialog-actions">
          <button type="button" data-dialog-action="cancel" className="settings-action" aria-keyshortcuts="Escape" aria-disabled={busy === 'export' || undefined} onClick={closeExportDialog}>
            {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
          </button>
          <button type="submit" className="settings-action" aria-keyshortcuts="Enter" aria-disabled={busy === 'export' || undefined}>
            {busy === 'export' ? t('backupExporting') : t('backupExportConfirm')}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
          </button>
        </div>
      </form>
    </SettingsDialog>}

    {preview && !preview.summary && <SettingsDialog
      title={t('backupUnlockHeading')}
      icon={<Lock />}
      description={preview.fileName}
      onClose={closeImportDialog}
      onConfirm={() => void handleImportUnlock()}
      className="settings-backup-dialog"
      loading={busy === 'unlock'}
      loadingLabel={t('working')}
    >
      <form className="settings-backup-form" onSubmit={(event) => { event.preventDefault(); void handleImportUnlock(); }}>
        <label className="settings-backup-field" htmlFor={`${id}-unlock-password`}>
          <span>{t('backupPasswordLabel')}</span>
          <input
            ref={unlockPasswordRef}
            id={`${id}-unlock-password`}
            type="password"
            data-initial-focus
            autoComplete="current-password"
            className="settings-text-input settings-backup-input"
            placeholder={t('backupPasswordEnterPlaceholder')}
            value={importPassword}
            readOnly={busy === 'unlock'}
            aria-invalid={unlockInvalid || undefined}
            onChange={(event) => { setImportPassword(event.target.value); setUnlockInvalid(false); }}
          />
        </label>
        <div className="settings-dialog-actions">
          <button type="button" data-dialog-action="cancel" className="settings-action" aria-keyshortcuts="Escape" aria-disabled={busy === 'unlock' || undefined} onClick={closeImportDialog}>
            {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
          </button>
          <button type="submit" className="settings-action" aria-keyshortcuts="Enter" aria-disabled={busy === 'unlock' || undefined}>
            {busy === 'unlock' ? t('backupUnlocking') : t('backupUnlock')}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
          </button>
        </div>
      </form>
    </SettingsDialog>}

    {preview && preview.summary && !replaceConfirming && <SettingsDialog
      title={t('backupImportHeading')}
      icon={<Upload />}
      description={previewDescription}
      onClose={closeImportDialog}
      onConfirm={() => void handleImportApply('merge')}
      className="settings-backup-dialog"
      loading={importing}
      loadingLabel={t('working')}
    >
      <p className="settings-backup-summary">
        {formatCounts(preview.summary.clipboardCount, preview.summary.imageCount)}
      </p>
      <p className="settings-field-note">{t('backupImportMethodHint')}</p>
      <div className="settings-dialog-actions">
        <button type="button" data-dialog-action="cancel" className="settings-action" aria-keyshortcuts="Escape" aria-disabled={importing || undefined} onClick={closeImportDialog}>
          {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
        </button>
        <button type="button" data-dialog-action="custom" className="settings-action clipboard-confirm-action" aria-disabled={importing || undefined} onClick={() => { if (!importing) setReplaceConfirming(true); }}>
          {t('backupImportReplace')}
        </button>
        <button type="button" data-dialog-action="confirm" className="settings-action" data-initial-focus aria-keyshortcuts="Enter" aria-disabled={importing || undefined} onClick={() => void handleImportApply('merge')}>
          {busy === 'import-merge' ? t('backupImporting') : t('backupImportMerge')}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
        </button>
      </div>
    </SettingsDialog>}

    {preview && preview.summary && replaceConfirming && <SettingsDialog
      role="alertdialog"
      destructive
      title={t('backupImportReplaceConfirmHeading')}
      icon={<AlertTriangle />}
      description={t('backupImportReplaceHint')}
      onClose={() => { if (!importing) setReplaceConfirming(false); }}
      onConfirm={() => void handleImportApply('replace')}
      className="settings-backup-dialog"
      loading={importing}
      loadingLabel={t('working')}
    >
      <p className="settings-backup-summary">
        {formatCounts(preview.summary.clipboardCount, preview.summary.imageCount)}
      </p>
      <div className="settings-dialog-actions">
        <button type="button" data-dialog-action="cancel" data-initial-focus className="settings-action" aria-keyshortcuts="Escape" aria-disabled={importing || undefined} onClick={() => { if (!importing) setReplaceConfirming(false); }}>
          {t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
        </button>
        <button type="button" data-dialog-action="confirm" className="settings-action clipboard-confirm-action" aria-disabled={importing || undefined} onClick={() => void handleImportApply('replace')}>
          {busy === 'import-replace' ? t('backupImporting') : t('backupImportReplaceConfirmAction')}
        </button>
      </div>
    </SettingsDialog>}
  </section>;
}

export function LogFolderSettings({
  t,
  locationsAvailable,
}: {
  t: Translate;
  locationsAvailable: boolean;
}) {
  const { location, locationError, reloadLocation, locationBusy, openDirectory } = useStorageLocationInfo(locationsAvailable, t);

  return <section aria-labelledby="settings-diagnostics">
    <div className="settings-section-heading">
      <h2 id="settings-diagnostics">{t('settingsDiagnosticsHeading')}</h2>
      {!locationsAvailable && <span className="settings-badge">{t('platformUnavailable')}</span>}
    </div>
    <div className="settings-group">
      <div className="settings-search-row" data-setting-key="system.logDir">
        <div className="settings-field storage-location-item">
          <div className="settings-field-main">
            <span className="settings-field-content">{t('storageLogDir')}</span>
            <p className="settings-field-subtitle">{t('storageLogDirDescription')}</p>
          </div>
          <div className="storage-location-detail">
            <p className="storage-location-path" title={location?.logDir ?? undefined}>{location?.logDir ?? '—'}</p>
            <div className="storage-location-actions">
              <button
                type="button"
                className="settings-action clipboard-icon-button"
                title={t('storageOpenLogFolder')}
                aria-label={t('storageOpenLogFolder')}
                disabled={!locationsAvailable || locationBusy !== null}
                onClick={() => void openDirectory('openLog', 'storage_open_log_dir')}
              >
                <FolderOpen aria-hidden="true" />
              </button>
            </div>
          </div>
        </div>
      </div>

      {locationError && <div className="settings-field" role="alert">
        <span className="settings-field-content settings-error">{t('nativeError')}</span>
        <button type="button" className="settings-action" onClick={reloadLocation}>{t('retry')}</button>
      </div>}
    </div>
  </section>;
}
