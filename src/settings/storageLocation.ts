import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { Translate } from '../shared/i18n';
import { useSettingsToast } from './SettingsToast';
import { useStorageTaskSnapshot, useStorageTaskStore } from './storageTaskState';

export interface StorageLocationInfo {
  dataDir: string;
  defaultDataDir: string;
  isCustomDataDir: boolean;
  logDir: string;
}

export function useStorageLocationInfo(locationsAvailable: boolean, t: Translate) {
  const toast = useSettingsToast();
  const storageTasks = useStorageTaskStore();
  const taskState = useStorageTaskSnapshot(storageTasks);
  const [location, setLocation] = useState<StorageLocationInfo>();
  const [locationError, setLocationError] = useState(false);
  const [locationVersion, setLocationVersion] = useState(0);
  const requestSeq = useRef(0);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (!locationsAvailable) return;
    let current = true;
    const seq = ++requestSeq.current;
    setLocationError(false);
    void invoke<StorageLocationInfo>('storage_location_info').then(
      (value) => {
        if (!current || seq !== requestSeq.current) return;
        if (value) setLocation(value);
        setLocationError(false);
      },
      () => {
        if (current && seq === requestSeq.current) setLocationError(true);
      },
    );
    return () => { current = false; };
  }, [locationsAvailable, locationVersion]);

  const reloadLocation = () => setLocationVersion((value) => value + 1);

  async function openDirectory(
    busyKind: 'openData' | 'openLog',
    commandName: 'storage_open_data_dir' | 'storage_open_log_dir',
  ) {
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

  return {
    location,
    setLocation,
    locationError,
    setLocationError,
    reloadLocation,
    locationBusy: taskState.locationBusy,
    openDirectory,
    storageTasks,
  };
}
