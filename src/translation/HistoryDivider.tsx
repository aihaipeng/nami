import { useEffect, useLayoutEffect, useRef } from 'react';
import type { ViewProps } from '../App';
import type { ClipboardDetailSide } from '../shared/contracts';

function clampWidth(value: number) {
  return Math.min(720, Math.max(280, value));
}

function previewTargets(divider: HTMLElement): HTMLElement[] {
  const targets: HTMLElement[] = [];
  const shell = divider.closest<HTMLElement>('.translation-shell');
  if (shell) {
    targets.push(shell);
    const workspace = shell.querySelector<HTMLElement>('.records-workspace');
    if (workspace) targets.push(workspace);
  } else {
    const workspace = divider.closest<HTMLElement>('.records-workspace') ?? divider.parentElement;
    if (workspace) targets.push(workspace);
    targets.push(document.documentElement);
  }
  return targets;
}

export function HistoryDivider({ t, width, detailSide = 'right', command, onStart, onEscape }: Pick<ViewProps, 't' | 'command'> & {
  width: number;
  detailSide?: ClipboardDetailSide;
  onStart?: () => void;
  onEscape?: () => void;
}) {
  const drag = useRef<{ startX: number; startWidth: number; lastWidth: number; nativeHistory: boolean } | null>(null);
  const frame = useRef(0);
  const dividerRef = useRef<HTMLDivElement>(null);

  function applyLocalPreview(divider: HTMLElement, next: number, resizing: boolean) {
    const px = `${next}px`;
    const shell = divider.closest<HTMLElement>('.translation-shell');
    if (shell) {
      if (resizing) shell.dataset.resizing = 'true';
      else delete shell.dataset.resizing;
    }
    for (const target of previewTargets(divider)) {
      target.style.setProperty('--history-extent', px);
      target.style.setProperty('--history-width', px);
    }
    divider.setAttribute('aria-valuenow', String(next));
  }

  useEffect(() => () => {
    cancelAnimationFrame(frame.current);
    frame.current = 0;
    const divider = dividerRef.current;
    const shell = divider?.closest<HTMLElement>('.translation-shell');
    if (shell) delete shell.dataset.resizing;
  }, []);

  useLayoutEffect(() => {
    const divider = dividerRef.current;
    if (!divider || drag.current) return;
    const shell = divider.closest<HTMLElement>('.translation-shell');
    if (shell) delete shell.dataset.resizing;
    const workspace = shell?.querySelector<HTMLElement>('.records-workspace');
    if (workspace) {
      workspace.style.removeProperty('--history-extent');
      workspace.style.removeProperty('--history-width');
    }
  }, [width]);

  const leftDetail = detailSide === 'left';

  function dragWidth(x: number) {
    const current = drag.current!;
    const delta = leftDetail ? current.startX - x : x - current.startX;
    return clampWidth(current.startWidth + delta);
  }

  function finishDrag(divider: HTMLDivElement, pointerId: number, x: number) {
    const current = drag.current;
    if (!current) return;
    const next = dragWidth(x);
    drag.current = null;
    cancelAnimationFrame(frame.current);
    frame.current = 0;
    if (!current.nativeHistory) {
      applyLocalPreview(divider, next, false);
    }
    if (divider.hasPointerCapture?.(pointerId)) {
      divider.releasePointerCapture?.(pointerId);
    } else {
      divider.releasePointerCapture?.(pointerId);
    }
    void command('clipboard_width_set', { width: next, initialize: false });
  }

  return <div ref={dividerRef} className="history-divider" role="separator" aria-label={t('resizeHistory')} aria-orientation="vertical" aria-valuemin={280} aria-valuemax={720} aria-valuenow={width} tabIndex={0}
    onKeyDown={(event) => {
      if (event.key === 'ArrowLeft' || event.key === 'ArrowRight' || event.key === 'Home' || event.key === 'End') {
        event.preventDefault();
        const nextWidth = event.key === 'Home'
          ? 280
          : event.key === 'End'
            ? 720
            : clampWidth(width + (event.key === 'ArrowRight' ? 24 : -24) * (leftDetail ? -1 : 1));
        void command('clipboard_width_set', { width: nextWidth, initialize: false });
      } else if (event.key === 'Escape' && onEscape) { event.preventDefault(); onEscape(); }
    }}
    onPointerDown={(event) => {
      if (event.button !== 0) return;
      event.preventDefault(); onStart?.();
      const nativeHistory = document.documentElement.dataset.nativeHistory === 'true';
      drag.current = { startX: event.screenX, startWidth: width, lastWidth: width, nativeHistory };
      event.currentTarget.setPointerCapture?.(event.pointerId);
    }}
    onPointerMove={(event) => {
      const current = drag.current;
      if (!current) return;
      const next = dragWidth(event.screenX);
      current.lastWidth = next;
      const divider = event.currentTarget;
      if (current.nativeHistory) {
        cancelAnimationFrame(frame.current);
        frame.current = requestAnimationFrame(() => {
          frame.current = 0;
          void command('clipboard_width_set', { width: next, initialize: false });
        });
        return;
      }
      if (frame.current) return;
      frame.current = requestAnimationFrame(() => {
        frame.current = 0;
        const active = drag.current;
        if (!active) return;
        applyLocalPreview(divider, active.lastWidth, true);
      });
    }}
    onPointerUp={(event) => {
      finishDrag(event.currentTarget, event.pointerId, event.screenX);
    }}
    onPointerCancel={(event) => {
      finishDrag(event.currentTarget, event.pointerId, event.screenX);
    }}
    onLostPointerCapture={(event) => {
      const current = drag.current;
      if (!current) return;
      drag.current = null;
      cancelAnimationFrame(frame.current);
      frame.current = 0;
      if (!current.nativeHistory) {
        applyLocalPreview(event.currentTarget, width, false);
      }
    }} />;
}
