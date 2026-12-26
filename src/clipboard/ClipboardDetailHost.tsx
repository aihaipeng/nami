import { lazy, Suspense, useEffect, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import type { ViewProps } from '../App';
import { useClipboardRightKeyBridge } from '../shared/clipboardRightKeys';
import { useRecordsPreviewShortcut } from '../shared/recordPreviewShortcut';

const LazyClipboardDetail = lazy(() => import('./ClipboardDetail').then((module) => ({ default: module.ClipboardDetail })));

export interface ClipboardDetailHostProps extends ViewProps {
  embedded?: boolean;
}

export function ClipboardDetailHost({
  t,
  snapshot,
  command,
  native,
  activity,
  embedded = false,
}: ClipboardDetailHostProps) {
  const state = snapshot.window;
  const clipboardRightVisible = state.clipboardVisible && state.clipboardDetailVisible;
  const [detailEverOpened, setDetailEverOpened] = useState(() => clipboardRightVisible);
  const [cacheClearEpoch, setCacheClearEpoch] = useState(0);
  if (clipboardRightVisible && !detailEverOpened) {
    setDetailEverOpened(true);
  }
  useEffect(() => {
    if (clipboardRightVisible || !detailEverOpened) return;
    const timer = window.setTimeout(() => {
      setDetailEverOpened(false);
    }, 3_000);
    return () => window.clearTimeout(timer);
  }, [clipboardRightVisible, detailEverOpened]);
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const subscription = listen('clipboard_cache_cleared', () => {
      if (!disposed) setCacheClearEpoch((value) => value + 1);
    });
    return () => {
      disposed = true;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native]);

  useRecordsPreviewShortcut({
    active: clipboardRightVisible,
    blocked: state.recordsEditorOpen,
    includedContainer: snapshot.capabilities.nativeHistory ? undefined : '.clipboard-right-panes',
    excludedContainers: '.translation-panel, .preview-bar',
    snapshot,
    native,
    onPreview: () => {
      void command('records_details_toggle', { returnFocus: true });
    },
  });
  useClipboardRightKeyBridge({
    active: clipboardRightVisible,
    snapshot,
    native,
  });

  const detailRevealed = clipboardRightVisible || state.rightExtent > 0;

  const panes = (
    <div hidden={!detailRevealed} className="clipboard-right-panes">
      <div hidden={!state.clipboardDetailVisible && state.rightExtent === 0} className="clipboard-detail-slot">
        {detailEverOpened && (
          <Suspense fallback={null}>
            <LazyClipboardDetail
              t={t}
              snapshot={snapshot}
              command={command}
              native={native}
              activity={activity}
              cacheClearEpoch={cacheClearEpoch}
              embedded={embedded}
            />
          </Suspense>
        )}
      </div>
    </div>
  );

  if (embedded) return panes;
  return (
    <div className="translation-shell" data-detail-side={state.clipboardDetailSide ?? 'right'}>
      <div className="translation-clip" aria-hidden={!clipboardRightVisible} inert={!clipboardRightVisible}>
        {panes}
      </div>
    </div>
  );
}
