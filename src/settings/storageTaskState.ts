import { createContext, useContext, useRef, useSyncExternalStore } from 'react';

export type CleanupBusyKind = 'preview-policy' | 'preview-manual' | 'apply';

export interface StorageTaskSnapshot {
  cleanupBusy: CleanupBusyKind | null;
}

export class StorageTaskStore {
  private snapshot: StorageTaskSnapshot = {
    cleanupBusy: null,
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

  setCleanupBusy(value: CleanupBusyKind | null) {
    this.update({ cleanupBusy: value });
  }

  hasHeavyTask(): boolean {
    return this.snapshot.cleanupBusy !== null;
  }

  hasBlockingCloseTask(allowMountedPreviewFlush = false): boolean {
    const { cleanupBusy } = this.snapshot;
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
