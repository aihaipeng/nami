import { Suspense, useEffect, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import type { ViewProps } from '../App';
import { useClipboardRightKeyBridge } from '../shared/clipboardRightKeys';
import { ClipboardDetailView } from '../shared/lazyView';
import { useRecordsPreviewShortcut } from '../shared/recordPreviewShortcut';

const DETAIL_HIDDEN_UNMOUNT_MS = 3_000;
const DETAIL_VISIBLE_IDLE_UNMOUNT_MS = 60_000;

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
  const detailRevealed = clipboardRightVisible || (state.clipboardVisible && state.rightExtent > 0);
  const [detailEverOpened, setDetailEverOpened] = useState(() => detailRevealed);
  const [cacheClearEpoch, setCacheClearEpoch] = useState(0);
  if (detailRevealed && !detailEverOpened) {
    setDetailEverOpened(true);
  }
  useEffect(() => {
    if (detailRevealed || !detailEverOpened) return;
    const delayMs = state.clipboardVisible ? DETAIL_VISIBLE_IDLE_UNMOUNT_MS : DETAIL_HIDDEN_UNMOUNT_MS;
    const timer = window.setTimeout(() => {
      setDetailEverOpened(false);
    }, delayMs);
    return () => window.clearTimeout(timer);
  }, [detailRevealed, detailEverOpened, state.clipboardVisible]);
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

  const panes = (
    <div hidden={!detailRevealed} className="clipboard-right-panes">
      <div hidden={!detailRevealed} className="clipboard-detail-slot">
        {detailEverOpened && (
          <Suspense fallback={null}>
            <ClipboardDetailView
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
