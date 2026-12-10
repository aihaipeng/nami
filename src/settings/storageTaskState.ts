import { createContext, useContext, useRef, useSyncExternalStore } from 'react';

export type LocationBusyKind = 'openData' | 'changeData' | 'resetData' | 'openLog';
export type CleanupBusyKind = 'preview-policy' | 'preview-manual' | 'apply';
export type BackupBusyKind = 'export' | 'pick' | 'unlock' | 'import-merge' | 'import-replace';

export interface StorageTaskSnapshot {
  locationBusy: LocationBusyKind | null;
  cleanupBusy: CleanupBusyKind | null;
  backupBusy: BackupBusyKind | null;
}

export class StorageTaskStore {
  private snapshot: StorageTaskSnapshot = {
    locationBusy: null,
    cleanupBusy: null,
    backupBusy: null,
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

  setCleanupBusy(value: CleanupBusyKind | null) {
    this.update({ cleanupBusy: value });
  }

  setBackupBusy(value: BackupBusyKind | null) {
    this.update({ backupBusy: value });
  }

  hasHeavyTask(): boolean {
    const { locationBusy, cleanupBusy, backupBusy } = this.snapshot;
    return locationBusy === 'changeData'
      || locationBusy === 'resetData'
      || cleanupBusy !== null
      || backupBusy !== null;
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
