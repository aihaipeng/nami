import { useEffect, useLayoutEffect, useMemo, useRef, type MouseEvent, type RefObject } from 'react';

const rowSelector = '.history-row:not([hidden]) .history-row-select';
// Pinned records render above the ordinary list; opening starts at the first ordinary record.
const unpinnedRowSelector = `.history-unpinned ${rowSelector}`;

export type RecordPointerHandler = ((event: MouseEvent<HTMLElement>, onTarget: () => void) => boolean) & {
  lock: (fallbackPos?: { x: number; y: number } | null) => void;
  rearm: (pos?: { x: number; y: number } | null) => void;
};

export function shouldConsumeRearmedPointer(event: { isTrusted?: boolean }) {
  return Boolean(event.isTrusted);
}

export function useRecordPointer(): RecordPointerHandler {
  const position = useRef<{ x: number; y: number } | null>(null);
  const rearm = useRef(false);
  useEffect(() => {
    const onBlur = () => { rearm.current = true; };
    window.addEventListener('blur', onBlur);
    return () => window.removeEventListener('blur', onBlur);
  }, []);
  return useMemo<RecordPointerHandler>(() => {
    const handler = ((event: MouseEvent<HTMLElement>, onTarget: () => void) => {
      const { clientX: x, clientY: y, buttons, currentTarget } = event;
      if (buttons) return false;
      // A list update or overlay dismiss may retarget a mouse event without moving the pointer.
      if (position.current?.x === x && position.current?.y === y) {
        rearm.current = false;
        return false;
      }
      // After window blur/re-reveal or overlay dismiss, WebKit dispatches a trusted mousemove
      // at the stationary resting cursor; seed coordinates without switching rows.
      if (rearm.current) {
        rearm.current = false;
        if (shouldConsumeRearmedPointer(event)) {
          position.current = { x, y };
          return false;
        }
      }
      position.current = { x, y };
      const focusedRow = document.activeElement?.closest('.history-row');
      if (focusedRow && focusedRow !== currentTarget && focusedRow.closest('.history-panel') === currentTarget.closest('.history-panel')) {
        const button = currentTarget.querySelector<HTMLButtonElement>('.history-row-select');
        if (button) {
          let focused = false;
          const mark = () => { focused = true; };
          button.addEventListener('focus', mark, { once: true });
          button.focus({ preventScroll: true });
          button.removeEventListener('focus', mark);
          if (focused) return true;
        }
      }
      onTarget();
      return true;
    }) as RecordPointerHandler;
    handler.lock = (fallbackPos?: { x: number; y: number } | null) => {
      if (position.current === null) {
        if (fallbackPos) {
          position.current = { x: fallbackPos.x, y: fallbackPos.y };
        } else {
          rearm.current = true;
        }
      }
    };
    handler.rearm = (pos?: { x: number; y: number } | null) => {
      rearm.current = true;
      position.current = pos && Number.isFinite(pos.x) && Number.isFinite(pos.y)
        ? { x: pos.x, y: pos.y }
        : null;
    };
    return handler;
  }, []);
}

export function useRecordsOpenFocus(search: RefObject<HTMLInputElement | null>, active: boolean, visible: boolean, request: number | undefined, preferList: boolean, canFocusList: boolean, settled: boolean, onTarget: (id: string | null) => void, keyboardId?: string) {
  const pending = useRef<{ origin: Element | null; recordId: string | null } | null>(null);
  const options = useRef({ preferList, onTarget });
  // Entering a view while the records stay visible returns to its last keyboard record; a hidden workspace opens on the first record.
  const shown = useRef(false);
  const lastRecord = useRef<string | null>(null);
  useLayoutEffect(() => { options.current = { preferList, onTarget }; }, [preferList, onTarget]);
  useLayoutEffect(() => {
    const switching = shown.current;
    shown.current = visible;
    pending.current = null;
    if (!active || request === undefined) return;
    const recordId = switching ? lastRecord.current : null;
    options.current.onTarget(options.current.preferList ? recordId : null);
    if (options.current.preferList) pending.current = { origin: document.activeElement, recordId };
    else search.current?.focus({ preventScroll: true });
  }, [active, request, search]);
  useLayoutEffect(() => {
    if (!active || pending.current) return;
    if (keyboardId !== undefined) {
      if (keyboardId) lastRecord.current = keyboardId;
      return;
    }
    const current = search.current?.closest('.history-panel')?.querySelector<HTMLElement>('.history-row[data-keyboard-current]')?.dataset.recordId;
    if (current) lastRecord.current = current;
  }, [active, keyboardId, search]);
  useLayoutEffect(() => {
    if (!pending.current) return;
    const { origin, recordId } = pending.current;
    if (document.activeElement !== origin && document.activeElement !== document.body) {
      pending.current = null;
      return;
    }
    // A copy that arrived while hidden may still be loading; focusing the cached page would miss it.
    const panel = canFocusList && settled ? search.current?.closest('.history-panel') : null;
    const resumed = panel && recordId
      ? [...panel.querySelectorAll<HTMLElement>('.history-row:not([hidden])')].find((row) => row.dataset.recordId === recordId) : null;
    const button = resumed?.querySelector<HTMLButtonElement>('.history-row-select')
      ?? panel?.querySelector<HTMLButtonElement>(unpinnedRowSelector) ?? panel?.querySelector<HTMLButtonElement>(rowSelector);
    if (button) {
      pending.current = null;
      options.current.onTarget(button.closest<HTMLElement>('[data-record-id]')?.dataset.recordId ?? null);
      button.focus({ preventScroll: true });
      return;
    }
    if (!settled) return;
    pending.current = null;
    options.current.onTarget(null);
    search.current?.focus({ preventScroll: true });
  });
}
