import { Suspense, useLayoutEffect, useRef, type CSSProperties } from 'react';
import type { ViewProps } from '../App';
import { cn } from '../lib/utils';
import { RecordsWorkspace } from '../shared/lazyView';
import { HistoryDivider } from '../translation/HistoryDivider';
import { ClipboardDetailHost } from './ClipboardDetailHost';

export function ClipboardHost(props: ViewProps) {
  const { t, snapshot, command } = props;
  const state = snapshot.window;
  const clipboardRightVisible = state.clipboardVisible && state.clipboardDetailVisible;
  const committedClipboardWidth = useRef(state.clipboardWidth);
  const clipboardWidthChanged = committedClipboardWidth.current !== state.clipboardWidth;
  useLayoutEffect(() => {
    committedClipboardWidth.current = state.clipboardWidth;
  }, [state.clipboardWidth]);

  const shellStyle = {
    '--history-width': `${state.clipboardWidth}px`,
    '--history-extent': `${state.clipboardExtent}px`,
    '--translation-extent': `${state.rightExtent}px`,
    '--clipboard-detail-width': `${state.clipboardDetailWidth}px`,
  } as CSSProperties;

  return (
    <div
      className={cn('translation-shell', state.clipboardVisible && 'with-history', !clipboardRightVisible && 'history-only')}
      data-detail-side={state.clipboardDetailSide ?? 'right'}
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
      {clipboardRightVisible && (
        <HistoryDivider
          t={t}
          width={state.clipboardWidth}
          detailSide={state.clipboardDetailSide}
          command={command}
        />
      )}
    </div>
  );
}
