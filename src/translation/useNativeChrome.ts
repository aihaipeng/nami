import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export interface ChromeState {
  sourceLabel: string;
  sourceWidth: number;
}

export function useNativeChrome(
  bridgeEnabled: boolean,
  active: boolean,
  state: ChromeState,
  onAction: () => void,
) {
  const [connected, setConnected] = useState(false);
  const [ready, setReady] = useState(false);
  const action = useRef(onAction);
  const activeRef = useRef(active);
  action.current = onAction;
  activeRef.current = active;
  useEffect(() => {
    if (!bridgeEnabled) { setConnected(false); setReady(false); return; }
    let disposed = false;
    const remove = listen<string>('translation_chrome_action', ({ payload }) => {
      if (!disposed && activeRef.current && payload === 'source') action.current();
    });
    void remove.then(() => { if (!disposed) setConnected(true); }).catch(() => {});
    return () => { disposed = true; void remove.then((unlisten) => unlisten()).catch(() => {}); };
  }, [bridgeEnabled]);
  const { sourceLabel, sourceWidth } = state;
  useEffect(() => {
    if (!bridgeEnabled || !connected || !active) return;
    let disposed = false;
    void invoke<boolean>('translation_chrome_update', {
      state: { sourceLabel, sourceWidth },
    }).then((installed) => { if (!disposed && installed === true) setReady(true); }).catch(() => {});
    return () => { disposed = true; };
  }, [bridgeEnabled, connected, active, sourceLabel, sourceWidth]);
  return bridgeEnabled && active && ready;
}
