import { Suspense, useEffect, useLayoutEffect, useRef, type CSSProperties } from 'react';
import type { ViewProps } from '../App';
import { cn } from '../lib/utils';
import { isClipboardDetailLoaded, loadClipboardDetail, RecordsWorkspace } from '../shared/lazyView';
import { HistoryDivider } from '../translation/HistoryDivider';
import { ClipboardDetailHost } from './ClipboardDetailHost';

export function ClipboardHost(props: ViewProps) {
  const { snapshot, native } = props;
  const state = snapshot.window;
  const detailSide = state.clipboardDetailSide ?? 'right';
  const clipboardRightVisible = state.clipboardVisible && state.clipboardDetailVisible;
  const fullCanvasWidth = state.clipboardWidth + state.clipboardDetailWidth;
  const windowsFullStage = native && snapshot.capabilities.platform === 'windows' && !snapshot.capabilities.nativeHistory;
  // Cross-platform: On Windows full-canvas stage, keep viewport bounds and offscreen detail
  // non-interactive (`inert`/`aria-hidden`) until `rightExtent > 0` actually reveals the pane,
  // so deferred offscreen pre-paint never steals Tab focus or shifts viewport overlays early.
  const detailExpanded = windowsFullStage
    ? state.rightExtent > 0
    : (clipboardRightVisible || state.rightExtent > 0);
  const detailInteractive = windowsFullStage
    ? (clipboardRightVisible && state.rightExtent > 0)
    : clipboardRightVisible;
  // On Windows full-canvas stage, keep `data-detail-side` locked to the predicted/active
  // `detailSide` in BOTH collapsed and expanded states so `.history-clip` sits at the exact
  // right-anchored coordinates before left-side expand/collapse and never flips flex-direction
  // mid-animation (eliminating 1-2 frame blank/flash races).
  const listViewportLeft = windowsFullStage
    ? (detailSide === 'left' ? state.clipboardDetailWidth : 0)
    : undefined;
  const listViewportWidth = windowsFullStage ? state.clipboardWidth : undefined;
  const viewportLeft = windowsFullStage
    ? (detailExpanded ? 0 : (listViewportLeft ?? 0))
    : undefined;
  const viewportWidth = windowsFullStage
    ? (detailExpanded ? fullCanvasWidth : state.clipboardWidth)
    : undefined;
  const committedClipboardWidth = useRef(state.clipboardWidth);
  const clipboardWidthChanged = committedClipboardWidth.current !== state.clipboardWidth;
  useLayoutEffect(() => {
    committedClipboardWidth.current = state.clipboardWidth;
  }, [state.clipboardWidth]);

  useEffect(() => {
    if (!state.clipboardVisible || isClipboardDetailLoaded()) return;
    const preload = () => {
      void loadClipboardDetail().catch(() => undefined);
    };
    if (typeof window.requestIdleCallback === 'function') {
      const idleId = window.requestIdleCallback(preload, { timeout: 450 });
      return () => { window.cancelIdleCallback?.(idleId); };
    }
    const timer = window.setTimeout(preload, 450);
    return () => window.clearTimeout(timer);
  }, [state.clipboardVisible]);

  useLayoutEffect(() => {
    const root = document.documentElement;
    root.style.setProperty('--wallpaper-canvas-width', `${fullCanvasWidth}px`);
    root.dataset.detailSide = detailSide;
    if (viewportLeft !== undefined && viewportWidth !== undefined) {
      root.style.setProperty('--viewport-left', `${viewportLeft}px`);
      root.style.setProperty('--viewport-width', `${viewportWidth}px`);
    } else {
      root.style.removeProperty('--viewport-left');
      root.style.removeProperty('--viewport-width');
    }
    if (listViewportLeft !== undefined && listViewportWidth !== undefined) {
      root.style.setProperty('--list-viewport-left', `${listViewportLeft}px`);
      root.style.setProperty('--list-viewport-width', `${listViewportWidth}px`);
    } else {
      root.style.removeProperty('--list-viewport-left');
      root.style.removeProperty('--list-viewport-width');
    }
    return () => {
      root.style.removeProperty('--wallpaper-canvas-width');
      root.style.removeProperty('--viewport-left');
      root.style.removeProperty('--viewport-width');
      root.style.removeProperty('--list-viewport-left');
      root.style.removeProperty('--list-viewport-width');
      delete root.dataset.detailSide;
    };
  }, [fullCanvasWidth, detailSide, viewportLeft, viewportWidth, listViewportLeft, listViewportWidth]);

  const shellStyle = {
    '--history-width': `${state.clipboardWidth}px`,
    '--history-extent': `${state.clipboardExtent}px`,
    '--clipboard-detail-width': `${state.clipboardDetailWidth}px`,
  } as CSSProperties;

  return (
    <div
      className={cn('translation-shell', state.clipboardVisible && 'with-history', !clipboardRightVisible && 'history-only')}
      data-detail-side={detailSide}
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
        aria-hidden={!detailInteractive}
        inert={!detailInteractive}
      >
        <ClipboardDetailHost {...props} embedded />
      </div>
      {detailExpanded && <HistoryDivider />}
    </div>
  );
}
