import { useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ActivityTracker } from '../shared/ActivityBeam';
import type { MessageKey, Translate } from '../shared/i18n';
import { SettingsDialog } from './SettingsDialog';
import { SettingsField } from './SettingsField';
import { useStorageTaskSnapshot, useStorageTaskStore } from './storageTaskState';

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

function errorKey(error: unknown, fallback: 'backupExportFailed' | 'backupImportFailed') {
  const code = typeof error === 'string' ? error : error instanceof Error ? error.message : '';
  if (code === 'backup_wrong_password') return 'backupWrongPassword';
  if (code === 'backup_password_required') return 'backupPasswordRequired';
  if (code === 'backup_invalid') return 'backupInvalid';
  if (code === 'backup_unsupported_version') return 'backupUnsupportedVersion';
  if (code === 'backup_changed' || code === 'backup_token_expired') return 'backupChanged';
  return fallback;
}

export function BackupSettings({ t, available, storageUnavailable = false, activity, onImported }: {
  t: Translate;
  available: boolean;
  storageUnavailable?: boolean;
  activity?: ActivityTracker;
  onImported?: () => void;
}) {
  const id = useId();
  const storageTasks = useStorageTaskStore();
  const taskState = useStorageTaskSnapshot(storageTasks);
  const busy = taskState.backupBusy;
  const status = taskState.backupStatus;
  const error = taskState.backupError;
  const importButton = useRef<HTMLButtonElement>(null);
  const exportConfirmRef = useRef<HTMLInputElement>(null);
  const unlockPasswordRef = useRef<HTMLInputElement>(null);
  const mounted = useRef(false);
  const importing = busy === 'import-merge' || busy === 'import-replace';
  const [exportOpen, setExportOpen] = useState(false);
  const [exportPassword, setExportPassword] = useState('');
  const [exportConfirm, setExportConfirm] = useState('');
  const [exportError, setExportError] = useState<MessageKey | null>(null);
  const [preview, setPreview] = useState<BackupImportPreview | null>(null);
  const [importPassword, setImportPassword] = useState('');
  const [unlockError, setUnlockError] = useState<MessageKey | null>(null);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  function formatCounts(clipboard: number, images: number) {
    return `${clipboard} ${t('backupClipboard')} · ${images} ${t('backupImages')}`;
  }

  function closeExportDialog() {
    if (busy === 'export') return;
    setExportOpen(false);
    setExportPassword('');
    setExportConfirm('');
    setExportError(null);
  }

  function closeImportDialog() {
    if (busy === 'unlock' || importing) return;
    setPreview(null);
    setImportPassword('');
    setUnlockError(null);
    requestAnimationFrame(() => { importButton.current?.focus({ preventScroll: true }); });
  }

  async function handleExportSubmit() {
    if (!available || storageTasks.getSnapshot().backupBusy !== null) return;
    if (exportPassword && exportPassword !== exportConfirm) {
      setExportError('backupPasswordMismatch');
      exportConfirmRef.current?.focus({ preventScroll: true });
      exportConfirmRef.current?.select();
      return;
    }
    const password = exportPassword || undefined;
    storageTasks.setBackupBusy('export');
    setExportError(null);
    storageTasks.setBackupError(null);
    storageTasks.setBackupStatus(null);
    activity?.(1);
    try {
      const summary = await invoke<BackupSummary | null>(
        'backup_export',
        password ? { password } : undefined,
      );
      if (mounted.current) {
        setExportOpen(false);
        setExportPassword('');
        setExportConfirm('');
      }
      if (summary) {
        storageTasks.setBackupStatus({ kind: 'exported', encrypted: Boolean(password), clipboard: summary.clipboardCount, images: summary.imageCount });
      }
    } catch (cause) {
      if (mounted.current) {
        setExportOpen(false);
        setExportPassword('');
        setExportConfirm('');
      }
      storageTasks.setBackupError(errorKey(cause, 'backupExportFailed'));
    } finally {
      activity?.(-1);
      storageTasks.setBackupBusy(null);
    }
  }

  async function handleImportPick() {
    if (!available || storageTasks.getSnapshot().backupBusy !== null) return;
    storageTasks.setBackupBusy('pick');
    storageTasks.setBackupError(null);
    storageTasks.setBackupStatus(null);
    setUnlockError(null);
    setImportPassword('');
    try {
      const picked = await invoke<BackupImportPreview | null>('backup_import_pick');
      if (mounted.current && picked) setPreview(picked);
    } catch (cause) {
      storageTasks.setBackupError(errorKey(cause, 'backupImportFailed'));
    } finally {
      storageTasks.setBackupBusy(null);
    }
  }

  async function handleImportUnlock() {
    if (!preview || storageTasks.getSnapshot().backupBusy !== null) return;
    if (!importPassword) {
      setUnlockError('backupPasswordRequired');
      unlockPasswordRef.current?.focus({ preventScroll: true });
      return;
    }
    const token = preview.token;
    storageTasks.setBackupBusy('unlock');
    setUnlockError(null);
    activity?.(1);
    let refocusUnlock = false;
    try {
      const summary = await invoke<BackupSummary>('backup_import_unlock', { token, password: importPassword });
      if (mounted.current) {
        setPreview((current) => current && current.token === token ? { ...current, summary } : current);
      }
    } catch (cause) {
      const code = typeof cause === 'string' ? cause : cause instanceof Error ? cause.message : '';
      if (code === 'backup_changed' || code === 'backup_token_expired') {
        if (mounted.current) {
          setPreview(null);
          setImportPassword('');
        }
        storageTasks.setBackupError(errorKey(cause, 'backupImportFailed'));
      } else if (mounted.current) {
        setUnlockError(errorKey(cause, 'backupImportFailed'));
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
    storageTasks.setBackupError(null);
    activity?.(1);
    try {
      const report = await invoke<BackupImportReport>('backup_import_apply', {
        token,
        mode,
        ...(password ? { password } : {}),
      });
      storageTasks.setBackupStatus({ kind: 'imported', clipboard: report.importedClipboard, images: report.restoredImages });
      if (mounted.current) {
        setPreview(null);
        setImportPassword('');
        setUnlockError(null);
        onImported?.();
        requestAnimationFrame(() => { importButton.current?.focus({ preventScroll: true }); });
      }
    } catch (cause) {
      storageTasks.setBackupError(errorKey(cause, 'backupImportFailed'));
      if (mounted.current) {
        setPreview(null);
        setImportPassword('');
        setUnlockError(null);
        requestAnimationFrame(() => { importButton.current?.focus({ preventScroll: true }); });
      }
    } finally {
      activity?.(-1);
      storageTasks.setBackupBusy(null);
    }
  }

  const statusText = status
    ? status.kind === 'exported'
      ? `${t('backupExported')}${status.encrypted ? ` (${t('backupEncryptedBadge')})` : ''} · ${formatCounts(status.clipboard, status.images)}`
      : `${t('backupImported')} · ${formatCounts(status.clipboard, status.images)}`
    : null;

  return <section aria-labelledby="settings-backup">
    <div className="settings-section-heading">
      <h2 id="settings-backup">{t('backupAndMigration')}</h2>
    </div>
    {available ? <div className="settings-group">
      <SettingsField label={t('backupLocalLabel')} subtitle={t('backupLocalDescription')} t={t}>
        <div className="settings-field-actions">
          <button type="button" className="settings-action" aria-disabled={busy !== null || undefined} onClick={() => {
            if (busy !== null) return;
            setExportPassword('');
            setExportConfirm('');
            setExportError(null);
            setExportOpen(true);
          }}>
            {busy === 'export' ? t('backupExporting') : t('backupExport')}
          </button>
          <button ref={importButton} type="button" className="settings-action" aria-disabled={busy !== null || undefined} onClick={() => void handleImportPick()}>
            {importing ? t('backupImporting') : t('backupImport')}
          </button>
        </div>
      </SettingsField>
      {statusText && <p className="settings-field-note settings-backup-status" role="status">{statusText}</p>}
      {error && <p className="settings-field-note" role="alert">{t(error)}</p>}
    </div> : <p className="settings-callout">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</p>}

    {exportOpen && <SettingsDialog
      title={t('backupExportHeading')}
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
            onChange={(event) => { setExportPassword(event.target.value); setExportError(null); }}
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
            onChange={(event) => { setExportConfirm(event.target.value); setExportError(null); }}
          />
        </label>}
        {exportError && <p className="settings-field-note" role="alert">{t(exportError)}</p>}
        <div className="settings-dialog-actions">
          <button type="button" data-dialog-action="cancel" className="settings-action" aria-keyshortcuts="Escape" disabled={busy === 'export'} onClick={closeExportDialog}>{t('clipboardCancel')}</button>
          <button type="submit" className="settings-action" aria-keyshortcuts="Enter" disabled={busy === 'export'}>
            {busy === 'export' ? t('backupExporting') : t('backupExportConfirm')}
          </button>
        </div>
      </form>
    </SettingsDialog>}

    {preview && !preview.summary && <SettingsDialog
      title={t('backupUnlockHeading')}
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
            onChange={(event) => { setImportPassword(event.target.value); setUnlockError(null); }}
          />
        </label>
        {unlockError && <p className="settings-field-note" role="alert">{t(unlockError)}</p>}
        <div className="settings-dialog-actions">
          <button type="button" data-dialog-action="cancel" className="settings-action" aria-keyshortcuts="Escape" disabled={busy === 'unlock'} onClick={closeImportDialog}>{t('clipboardCancel')}</button>
          <button type="submit" className="settings-action" aria-keyshortcuts="Enter" disabled={busy === 'unlock'}>
            {busy === 'unlock' ? t('backupUnlocking') : t('backupUnlock')}
          </button>
        </div>
      </form>
    </SettingsDialog>}

    {preview && preview.summary && <SettingsDialog
      title={t('backupImportHeading')}
      description={preview.encrypted ? `${preview.fileName} · ${t('backupEncryptedBadge')}` : preview.fileName}
      onClose={closeImportDialog}
      onConfirm={() => void handleImportApply('merge')}
      className="settings-backup-dialog"
      loading={importing}
      loadingLabel={t('working')}
    >
      <p className="settings-backup-summary">
        {formatCounts(preview.summary.clipboardCount, preview.summary.imageCount)}
      </p>
      <p className="settings-field-note">{t('backupImportReplaceHint')}</p>
      <div className="settings-dialog-actions">
        <button type="button" data-dialog-action="cancel" className="settings-action" aria-keyshortcuts="Escape" disabled={importing} onClick={closeImportDialog}>{t('clipboardCancel')}</button>
        <button type="button" data-dialog-action="custom" className="settings-action clipboard-confirm-action" disabled={importing} onClick={() => void handleImportApply('replace')}>{busy === 'import-replace' ? t('backupImporting') : t('backupImportReplace')}</button>
        <button type="button" className="settings-action" data-initial-focus aria-keyshortcuts="Enter" disabled={importing} onClick={() => void handleImportApply('merge')}>{busy === 'import-merge' ? t('backupImporting') : t('backupImportMerge')}</button>
      </div>
    </SettingsDialog>}
  </section>;
}
