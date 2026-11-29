import { createContext, useContext, useRef, useSyncExternalStore } from 'react';
import type { MessageKey } from '../shared/i18n';

export type LocationBusyKind = 'openData' | 'changeData' | 'resetData' | 'openLog';
export type CleanupBusyKind = 'preview-policy' | 'preview-manual' | 'apply';
export type BackupBusyKind = 'export' | 'pick' | 'unlock' | 'import-merge' | 'import-replace';

export type BackupStatus =
  | { kind: 'exported'; encrypted: boolean; clipboard: number; images: number }
  | { kind: 'imported'; clipboard: number; images: number };

export interface StorageTaskSnapshot {
  locationBusy: LocationBusyKind | null;
  locationFeedback?: { key: MessageKey; error?: boolean };
  cleanupBusy: CleanupBusyKind | null;
  cleanupFeedback?: { message: MessageKey; error?: boolean };
  backupBusy: BackupBusyKind | null;
  backupStatus: BackupStatus | null;
  backupError: MessageKey | null;
}

export class StorageTaskStore {
  private snapshot: StorageTaskSnapshot = {
    locationBusy: null,
    locationFeedback: undefined,
    cleanupBusy: null,
    cleanupFeedback: undefined,
    backupBusy: null,
    backupStatus: null,
    backupError: null,
  };
  private listeners = new Set<() => void>();

  getSnapshot = (): StorageTaskSnapshot => this.snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  private update(patch: Partial<StorageTaskSnapshot>) {
    this.snapshot = { ...this.snapshot, ...patch };
    for (const listener of this.listeners) listener();
  }

  setLocationBusy(value: LocationBusyKind | null) {
    this.update({ locationBusy: value });
  }

  setLocationFeedback(value: { key: MessageKey; error?: boolean } | undefined) {
    this.update({ locationFeedback: value });
  }

  setCleanupBusy(value: CleanupBusyKind | null) {
    this.update({ cleanupBusy: value });
  }

  setCleanupFeedback(value: { message: MessageKey; error?: boolean } | undefined) {
    this.update({ cleanupFeedback: value });
  }

  setBackupBusy(value: BackupBusyKind | null) {
    this.update({ backupBusy: value });
  }

  setBackupStatus(value: BackupStatus | null) {
    this.update({ backupStatus: value });
  }

  setBackupError(value: MessageKey | null) {
    this.update({ backupError: value });
  }

  hasBlockingCloseTask(allowMountedPreviewFlush = false): boolean {
    const { locationBusy, cleanupBusy, backupBusy } = this.snapshot;
    if (locationBusy === 'changeData' || locationBusy === 'resetData') return true;
    if (
      backupBusy === 'export'
      || backupBusy === 'unlock'
      || backupBusy === 'import-merge'
      || backupBusy === 'import-replace'
    ) {
      return true;
    }
    if (cleanupBusy === 'apply' || cleanupBusy === 'preview-manual') return true;
    if (cleanupBusy === 'preview-policy' && !allowMountedPreviewFlush) return true;
    return false;
  }
}

export const StorageTaskContext = createContext<StorageTaskStore | null>(null);

export function useStorageTaskStore(): StorageTaskStore {
  const fromContext = useContext(StorageTaskContext);
  const fallback = useRef<StorageTaskStore | null>(null);
  if (fromContext) return fromContext;
  if (!fallback.current) fallback.current = new StorageTaskStore();
  return fallback.current;
}

export function useStorageTaskSnapshot(store: StorageTaskStore): StorageTaskSnapshot {
  return useSyncExternalStore(store.subscribe, store.getSnapshot, store.getSnapshot);
}
