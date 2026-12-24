import { Suspense, useLayoutEffect, useRef, type CSSProperties } from 'react';
import type { ViewProps } from '../App';
import { cn } from '../lib/utils';
import { RecordsWorkspace } from '../shared/lazyView';
import { HistoryDivider } from '../translation/HistoryDivider';
import { ClipboardDetailHost } from './ClipboardDetailHost';

export function ClipboardHost(props: ViewProps) {
  const { snapshot, native } = props;
  const state = snapshot.window;
  const detailSide = state.clipboardDetailSide ?? 'right';
  const clipboardRightVisible = state.clipboardVisible && state.clipboardDetailVisible;
  const detailExpanded = clipboardRightVisible || state.rightExtent > 0;
  const fullCanvasWidth = state.clipboardWidth + state.clipboardDetailWidth;
  const windowsFullStage = native && snapshot.capabilities.platform === 'windows' && !snapshot.capabilities.nativeHistory;
  // On Windows full-canvas stage, collapsed state always keeps `.history-clip` at x=0
  // (`flex-direction: row`) so `child_x` stays 0 during drags and after left-detail collapse.
  const effectiveDetailSide = windowsFullStage && !detailExpanded ? 'right' : detailSide;
  const viewportLeft = windowsFullStage ? 0 : undefined;
  const viewportWidth = windowsFullStage
    ? (detailExpanded ? fullCanvasWidth : state.clipboardWidth)
    : undefined;
  const committedClipboardWidth = useRef(state.clipboardWidth);
  const clipboardWidthChanged = committedClipboardWidth.current !== state.clipboardWidth;
  useLayoutEffect(() => {
    committedClipboardWidth.current = state.clipboardWidth;
  }, [state.clipboardWidth]);

  useLayoutEffect(() => {
    const root = document.documentElement;
    root.style.setProperty('--wallpaper-canvas-width', `${fullCanvasWidth}px`);
    root.dataset.detailSide = effectiveDetailSide;
    if (viewportLeft !== undefined && viewportWidth !== undefined) {
      root.style.setProperty('--viewport-left', `${viewportLeft}px`);
      root.style.setProperty('--viewport-width', `${viewportWidth}px`);
    } else {
      root.style.removeProperty('--viewport-left');
      root.style.removeProperty('--viewport-width');
    }
    return () => {
      root.style.removeProperty('--wallpaper-canvas-width');
      root.style.removeProperty('--viewport-left');
      root.style.removeProperty('--viewport-width');
      delete root.dataset.detailSide;
    };
  }, [fullCanvasWidth, effectiveDetailSide, viewportLeft, viewportWidth]);

  const shellStyle = {
    '--history-width': `${state.clipboardWidth}px`,
    '--history-extent': `${state.clipboardExtent}px`,
    '--translation-extent': `${state.rightExtent}px`,
    '--clipboard-detail-width': `${state.clipboardDetailWidth}px`,
  } as CSSProperties;

  return (
    <div
      className={cn('translation-shell', state.clipboardVisible && 'with-history', !clipboardRightVisible && 'history-only')}
      data-detail-side={effectiveDetailSide}
      data-viewport-left={viewportLeft}
      data-viewport-width={viewportWidth}
      style={shellStyle}
    >
      <div
        className="history-clip"
        style={clipboardWidthChanged ? { transition: 'none' } : undefined}
        hidden={!state.clipboardVisible && state.clipboardExtent === 0}
        aria-hidden={!state.clipboardVisible}
        inert={!state.clipboardVisible}
      >
        <Suspense fallback={null}>
          <RecordsWorkspace {...props} />
        </Suspense>
      </div>
      <div
        className="translation-clip"
        hidden={!clipboardRightVisible && state.rightExtent === 0}
        aria-hidden={!clipboardRightVisible}
        inert={!clipboardRightVisible}
      >
        <ClipboardDetailHost {...props} embedded />
      </div>
      {(clipboardRightVisible || state.rightExtent > 0) && <HistoryDivider />}
    </div>
  );
}
