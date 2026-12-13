import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from 'react';
import type { HistoryListHandle } from '../shared/HistoryList';
import { ROW_GAP_PX } from '../shared/virtualList';
import type { ClipboardRecord } from './useClipboard';

export type ReorderScope = 'pinned' | 'favorites';

export const REORDER_DRAG_THRESHOLD_PX = 5;
export const REORDER_EDGE_ZONE_PX = 44;
export const REORDER_OUTSIDE_TOLERANCE_PX = 4;

export function computeTargetIndex(
  tops: readonly number[],
  heights: readonly number[],
  fromIndex: number,
  dy: number,
): number {
  const count = tops.length;
  if (count <= 1 || fromIndex < 0 || fromIndex >= count) return fromIndex;
  let target = fromIndex;
  if (dy < 0) {
    const dragTop = tops[fromIndex] + dy;
    for (let i = fromIndex - 1; i >= 0; i -= 1) {
      if (dragTop < tops[i] + heights[i] / 2) target = i;
      else break;
    }
  } else if (dy > 0) {
    const dragBottom = tops[fromIndex] + heights[fromIndex] + dy;
    for (let i = fromIndex + 1; i < count; i += 1) {
      if (dragBottom > tops[i] + heights[i] / 2) target = i;
      else break;
    }
  }
  return target;
}

export function computeReorderAnchors(
  ids: readonly string[],
  fromIndex: number,
  targetIndex: number,
): { beforeId: string | null; afterId: string | null } | null {
  if (fromIndex < 0 || fromIndex >= ids.length || targetIndex < 0 || targetIndex >= ids.length || targetIndex === fromIndex) {
    return null;
  }
  const remaining: string[] = [];
  for (let i = 0; i < ids.length; i += 1) {
    if (i !== fromIndex) remaining.push(ids[i]);
  }
  return {
    beforeId: targetIndex > 0 ? (remaining[targetIndex - 1] ?? null) : null,
    afterId: targetIndex < remaining.length ? (remaining[targetIndex] ?? null) : null,
  };
}

export function computeEdgeScrollSpeed(clientY: number, rectTop: number, rectBottom: number): number {
  if (rectBottom - rectTop <= 0) return 0;
  if (clientY < rectTop + REORDER_EDGE_ZONE_PX) {
    const ratio = Math.max(0, Math.min(1, (rectTop + REORDER_EDGE_ZONE_PX - clientY) / REORDER_EDGE_ZONE_PX));
    return -Math.round(2 + ratio * ratio * 12);
  }
  if (clientY > rectBottom - REORDER_EDGE_ZONE_PX) {
    const ratio = Math.max(0, Math.min(1, (clientY - (rectBottom - REORDER_EDGE_ZONE_PX)) / REORDER_EDGE_ZONE_PX));
    return Math.round(2 + ratio * ratio * 12);
  }
  return 0;
}

function desiredShiftForIndex(index: number, fromIndex: number, targetIndex: number, slotHeight: number): number {
  if (index === fromIndex) return 0;
  if (targetIndex > fromIndex && index > fromIndex && index <= targetIndex) return -slotHeight;
  if (targetIndex < fromIndex && index >= targetIndex && index < fromIndex) return slotHeight;
  return 0;
}

interface ActiveDragSession {
  scope: ReorderScope;
  recordId: string;
  pointerId: number;
  startY: number;
  pointerY: number;
  initialScrollTop: number;
  scroller: HTMLDivElement | null;
  container: HTMLElement;
  viewportRect: { left: number; right: number; top: number; bottom: number };
  scrollerRect: { top: number; bottom: number };
  ids: string[];
  idToIndex: Map<string, number>;
  tops: number[];
  heights: number[];
  fromIndex: number;
  targetIndex: number;
  slotHeight: number;
  minDy: number;
  maxDy: number;
  lastDy: number;
  dragRow: HTMLElement | null;
  rowElements: Map<string, HTMLElement>;
  appliedShifts: Map<HTMLElement, number>;
  rafId: number | null;
  captureTarget: HTMLElement | null;
}

interface PendingDrag {
  scope: ReorderScope;
  recordId: string;
  pointerId: number;
  startX: number;
  startY: number;
  target: HTMLElement;
  container: HTMLElement;
  scroller: HTMLDivElement | null;
  viewportRect: { left: number; right: number; top: number; bottom: number };
  groupRecords: readonly ClipboardRecord[];
}

export function useClipboardReorder({
  enabledPinned,
  enabledFavorites,
  canExternalDrag,
  listRef,
  pinnedListRef,
  listHandleRef,
  pinnedRecords,
  ordinaryRecords,
  onCommit,
  onExternalDrag,
  onDragActivate,
  onNearEnd,
}: {
  enabledPinned: boolean;
  enabledFavorites: boolean;
  canExternalDrag: boolean;
  listRef: RefObject<HTMLDivElement | null>;
  pinnedListRef: RefObject<HTMLDivElement | null>;
  listHandleRef: RefObject<HistoryListHandle | null>;
  pinnedRecords: readonly ClipboardRecord[];
  ordinaryRecords: readonly ClipboardRecord[];
  onCommit: (scope: ReorderScope, recordId: string, beforeId: string | null, afterId: string | null) => Promise<boolean> | void;
  onExternalDrag: (recordId: string) => void;
  onDragActivate?: () => void;
  onNearEnd?: (element: HTMLDivElement) => void;
}) {
  const [activeDragId, setActiveDragId] = useState<string | null>(null);
  const pendingRef = useRef<PendingDrag | null>(null);
  const sessionRef = useRef<ActiveDragSession | null>(null);
  const suppressClickRef = useRef(false);
  const suppressClickTimerRef = useRef<number | null>(null);
  const listenersCleanupRef = useRef<(() => void) | null>(null);

  const scheduleClickSuppressionReset = useCallback(() => {
    suppressClickRef.current = true;
    if (suppressClickTimerRef.current !== null) {
      window.clearTimeout(suppressClickTimerRef.current);
    }
    suppressClickTimerRef.current = window.setTimeout(() => {
      suppressClickTimerRef.current = null;
      suppressClickRef.current = false;
    }, 0);
  }, []);

  const clearClickSuppression = useCallback(() => {
    suppressClickRef.current = false;
    if (suppressClickTimerRef.current !== null) {
      window.clearTimeout(suppressClickTimerRef.current);
      suppressClickTimerRef.current = null;
    }
  }, []);

  const optionsRef = useRef({
    enabledPinned,
    enabledFavorites,
    canExternalDrag,
    pinnedRecords,
    ordinaryRecords,
    onCommit,
    onExternalDrag,
    onDragActivate,
    onNearEnd,
  });
  optionsRef.current = {
    enabledPinned,
    enabledFavorites,
    canExternalDrag,
    pinnedRecords,
    ordinaryRecords,
    onCommit,
    onExternalDrag,
    onDragActivate,
    onNearEnd,
  };

  const cleanupDomAndTimers = useCallback((session: ActiveDragSession | null) => {
    listenersCleanupRef.current?.();
    listenersCleanupRef.current = null;
    pendingRef.current = null;
    if (!session) return;
    if (session.rafId !== null && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(session.rafId);
    }
    session.rafId = null;
    session.container.removeAttribute('data-reordering');
    for (const row of session.container.querySelectorAll<HTMLElement>(':scope > .history-row')) {
      row.removeAttribute('data-dragging');
      row.style.transform = '';
      row.style.transition = '';
    }
    for (const row of session.appliedShifts.keys()) {
      row.removeAttribute('data-dragging');
      row.style.transform = '';
      row.style.transition = '';
    }
    session.dragRow?.removeAttribute('data-dragging');
    if (session.dragRow) session.dragRow.style.transform = '';
    if (session.captureTarget && typeof session.captureTarget.releasePointerCapture === 'function') {
      try {
        if (!session.captureTarget.hasPointerCapture || session.captureTarget.hasPointerCapture(session.pointerId)) {
          session.captureTarget.releasePointerCapture(session.pointerId);
        }
      } catch {
        // Ignore jsdom / already-released capture.
      }
    }
    sessionRef.current = null;
    setActiveDragId(null);
  }, []);

  const syncSiblingShifts = useCallback((session: ActiveDragSession, instantMount = false) => {
    for (const [id, row] of session.rowElements) {
      if (id === session.recordId) continue;
      const index = session.idToIndex.get(id);
      if (index === undefined) continue;
      const shift = desiredShiftForIndex(index, session.fromIndex, session.targetIndex, session.slotHeight);
      const prevShift = session.appliedShifts.get(row);
      if (prevShift === shift) continue;
      if (instantMount && prevShift === undefined) {
        row.style.transition = 'none';
      }
      row.style.transform = shift === 0 ? '' : `translate3d(0, ${shift}px, 0)`;
      if (instantMount && prevShift === undefined && typeof requestAnimationFrame === 'function') {
        requestAnimationFrame(() => {
          if (sessionRef.current === session) row.style.transition = '';
        });
      }
      session.appliedShifts.set(row, shift);
    }
  }, []);

  const extendFavoritesSession = useCallback((session: ActiveDragSession) => {
    if (session.scope !== 'favorites') return;
    const nextRecords = optionsRef.current.ordinaryRecords;
    const prevCount = session.ids.length;
    if (nextRecords.length <= prevCount) return;
    for (let i = 0; i < prevCount; i += 1) {
      if (nextRecords[i]?.id !== session.ids[i]) return;
    }
    const metrics = listHandleRef.current?.getVirtualMetrics();
    const useVirtualMetrics = Boolean(
      metrics?.virtualized
      && metrics.offsets
      && metrics.offsets.length === nextRecords.length + 1,
    );
    let cursorTop = prevCount > 0
      ? session.tops[prevCount - 1] + session.heights[prevCount - 1] + ROW_GAP_PX
      : 0;
    for (let i = prevCount; i < nextRecords.length; i += 1) {
      const id = nextRecords[i].id;
      session.ids.push(id);
      session.idToIndex.set(id, i);
      if (useVirtualMetrics && metrics?.offsets) {
        const top = metrics.offsets[i];
        const stride = metrics.offsets[i + 1] - metrics.offsets[i];
        const height = Math.max(1, stride - (i < nextRecords.length - 1 ? ROW_GAP_PX : 0));
        session.tops.push(top);
        session.heights.push(height);
        cursorTop = top + height + ROW_GAP_PX;
      } else {
        const rowEl = session.rowElements.get(id);
        const measuredHeight = rowEl ? rowEl.offsetHeight : 0;
        const height = measuredHeight > 0 ? measuredHeight : 72;
        const top = measuredHeight > 0 ? rowEl!.offsetTop : cursorTop;
        session.tops.push(top);
        session.heights.push(height);
        cursorTop = top + height + ROW_GAP_PX;
      }
    }
    const lastIdx = session.ids.length - 1;
    session.maxDy = (session.tops[lastIdx] + session.heights[lastIdx] - session.heights[session.fromIndex])
      - session.tops[session.fromIndex]
      + 8;
  }, [listHandleRef]);

  const syncVirtualWindow = useCallback(() => {
    const session = sessionRef.current;
    if (!session) return;
    const rows = session.container.querySelectorAll<HTMLElement>(':scope > .history-row:not([hidden])');
    const nextMap = new Map<string, HTMLElement>();
    for (const row of rows) {
      const id = row.dataset.recordId;
      if (!id) continue;
      nextMap.set(id, row);
    }
    session.rowElements = nextMap;
    extendFavoritesSession(session);
    const dragRow = nextMap.get(session.recordId) ?? null;
    session.dragRow = dragRow;
    if (dragRow) {
      dragRow.setAttribute('data-dragging', 'true');
      dragRow.style.transform = `translate3d(0, ${session.lastDy}px, 0)`;
    }
    syncSiblingShifts(session, true);
  }, [extendFavoritesSession, syncSiblingShifts]);

  useEffect(() => {
    const session = sessionRef.current;
    if (!session || session.scope !== 'favorites') return;
    const beforeLen = session.ids.length;
    extendFavoritesSession(session);
    if (session.ids.length > beforeLen) {
      syncSiblingShifts(session, true);
    }
  }, [ordinaryRecords, extendFavoritesSession, syncSiblingShifts]);

  const scheduleFrameRef = useRef<() => void>(() => {});

  const runFrame = useCallback(() => {
    const session = sessionRef.current;
    if (!session) return;
    session.rafId = null;

    let scrollSpeed = 0;
    if (session.scroller && session.scroller.scrollHeight > session.scroller.clientHeight + 1) {
      scrollSpeed = computeEdgeScrollSpeed(session.pointerY, session.scrollerRect.top, session.scrollerRect.bottom);
      if (scrollSpeed !== 0) {
        const maxScroll = Math.max(0, session.scroller.scrollHeight - session.scroller.clientHeight);
        const beforeTop = session.scroller.scrollTop;
        const nextTop = Math.max(0, Math.min(maxScroll, beforeTop + scrollSpeed));
        if (nextTop !== beforeTop) {
          session.scroller.scrollTop = nextTop;
          optionsRef.current.onNearEnd?.(session.scroller);
        } else {
          scrollSpeed = 0;
        }
      }
    }

    const scrollDelta = session.scroller ? session.scroller.scrollTop - session.initialScrollTop : 0;
    const rawDy = (session.pointerY - session.startY) + scrollDelta;
    const dy = Math.max(session.minDy, Math.min(session.maxDy, rawDy));
    session.lastDy = dy;
    if (session.dragRow) {
      session.dragRow.style.transform = `translate3d(0, ${dy}px, 0)`;
    }

    const nextTarget = computeTargetIndex(session.tops, session.heights, session.fromIndex, dy);
    if (nextTarget !== session.targetIndex) {
      session.targetIndex = nextTarget;
      syncSiblingShifts(session, false);
    }

    if (scrollSpeed !== 0) {
      scheduleFrameRef.current();
    }
  }, [syncSiblingShifts]);

  const scheduleFrame = useCallback(() => {
    const session = sessionRef.current;
    if (!session || session.rafId !== null) return;
    if (typeof requestAnimationFrame === 'function') {
      session.rafId = requestAnimationFrame(runFrame);
    } else {
      runFrame();
    }
  }, [runFrame]);
  scheduleFrameRef.current = scheduleFrame;

  const activatePending = useCallback((pending: PendingDrag, clientY: number) => {
    const { scope, recordId, pointerId, startY, container, scroller, viewportRect, groupRecords, target } = pending;
    pendingRef.current = null;
    if (groupRecords.length < 2) {
      listenersCleanupRef.current?.();
      listenersCleanupRef.current = null;
      return;
    }
    const ids = groupRecords.map((record) => record.id);
    const idToIndex = new Map<string, number>();
    for (let i = 0; i < ids.length; i += 1) idToIndex.set(ids[i], i);
    const fromIndex = idToIndex.get(recordId) ?? -1;
    if (fromIndex < 0) {
      listenersCleanupRef.current?.();
      listenersCleanupRef.current = null;
      return;
    }

    // Batch-read DOM geometry before any style/attribute mutation.
    const rowElements = new Map<string, HTMLElement>();
    for (const row of container.querySelectorAll<HTMLElement>(':scope > .history-row:not([hidden])')) {
      const id = row.dataset.recordId;
      if (id) rowElements.set(id, row);
    }
    const dragRow = rowElements.get(recordId) ?? target.closest<HTMLElement>('.history-row');
    if (!dragRow) {
      listenersCleanupRef.current?.();
      listenersCleanupRef.current = null;
      return;
    }

    const tops: number[] = new Array(ids.length);
    const heights: number[] = new Array(ids.length);
    const metrics = scope === 'favorites' ? listHandleRef.current?.getVirtualMetrics() : undefined;
    if (scope === 'favorites' && metrics?.virtualized && metrics.offsets && metrics.offsets.length === ids.length + 1) {
      for (let i = 0; i < ids.length; i += 1) {
        tops[i] = metrics.offsets[i];
        const stride = metrics.offsets[i + 1] - metrics.offsets[i];
        heights[i] = Math.max(1, stride - (i < ids.length - 1 ? ROW_GAP_PX : 0));
      }
    } else {
      let cursorTop = 0;
      for (let i = 0; i < ids.length; i += 1) {
        const rowEl = rowElements.get(ids[i]);
        const h = rowEl ? rowEl.offsetHeight : 72;
        const t = rowEl ? rowEl.offsetTop : cursorTop;
        tops[i] = t;
        heights[i] = h;
        cursorTop = t + h + ROW_GAP_PX;
      }
    }

    const scrollerBox = scroller?.getBoundingClientRect();
    const scrollerRect = scrollerBox && scrollerBox.height > 0
      ? { top: scrollerBox.top, bottom: scrollerBox.bottom }
      : { top: viewportRect.top, bottom: viewportRect.bottom };
    const slotHeight = (heights[fromIndex] || dragRow.offsetHeight || 68) + ROW_GAP_PX;
    const minDy = tops[0] - tops[fromIndex] - 8;
    const lastIdx = ids.length - 1;
    const maxDy = (tops[lastIdx] + heights[lastIdx] - heights[fromIndex]) - tops[fromIndex] + 8;

    optionsRef.current.onDragActivate?.();
    container.setAttribute('data-reordering', 'true');
    dragRow.setAttribute('data-dragging', 'true');
    if (typeof target.setPointerCapture === 'function') {
      try {
        target.setPointerCapture(pointerId);
      } catch {
        // Ignore synthetic pointer ids in unit tests.
      }
    }

    const session: ActiveDragSession = {
      scope,
      recordId,
      pointerId,
      startY,
      pointerY: clientY,
      initialScrollTop: scroller?.scrollTop ?? 0,
      scroller,
      container,
      viewportRect,
      scrollerRect,
      ids,
      idToIndex,
      tops,
      heights,
      fromIndex,
      targetIndex: fromIndex,
      slotHeight,
      minDy,
      maxDy,
      lastDy: 0,
      dragRow,
      rowElements,
      appliedShifts: new Map(),
      rafId: null,
      captureTarget: target,
    };
    sessionRef.current = session;
    setActiveDragId(recordId);
    runFrame();
  }, [listHandleRef, runFrame]);

  useEffect(() => () => {
    clearClickSuppression();
    cleanupDomAndTimers(sessionRef.current);
  }, [cleanupDomAndTimers, clearClickSuppression]);

  useEffect(() => {
    if (!enabledPinned && !enabledFavorites && (pendingRef.current || sessionRef.current)) {
      cleanupDomAndTimers(sessionRef.current);
    }
  }, [enabledPinned, enabledFavorites, cleanupDomAndTimers]);

  const handlePointerDown = useCallback((event: ReactPointerEvent<HTMLButtonElement>, record: ClipboardRecord) => {
    if (event.button !== 0 || event.isPrimary === false) return;
    const opts = optionsRef.current;
    const scope: ReorderScope | null = record.isPinned
      ? (opts.enabledPinned ? 'pinned' : null)
      : (opts.enabledFavorites && record.isFavorite ? 'favorites' : null);
    if (!scope) return;

    const groupRecords = scope === 'pinned' ? opts.pinnedRecords : opts.ordinaryRecords;
    if (groupRecords.length < 2) return;

    const target = event.currentTarget;
    const rowEl = target.closest<HTMLElement>('.history-row');
    if (!rowEl) return;
    const container = scope === 'pinned'
      ? pinnedListRef.current
      : listRef.current?.querySelector<HTMLElement>('.history-items') ?? null;
    if (!container) return;

    cleanupDomAndTimers(sessionRef.current);
    clearClickSuppression();

    const scroller = scope === 'pinned'
      ? (pinnedListRef.current?.dataset.overflow === 'true' ? listRef.current : null)
      : listRef.current;
    const viewport = container.closest<HTMLElement>('.history-viewport') ?? scroller ?? container;
    const vpRect = viewport.getBoundingClientRect();
    const hasRect = vpRect.width > 0 || vpRect.height > 0;
    const viewportRect = hasRect
      ? { left: vpRect.left, right: vpRect.right, top: vpRect.top, bottom: vpRect.bottom }
      : { left: 0, right: window.innerWidth || 1024, top: 0, bottom: window.innerHeight || 768 };

    pendingRef.current = {
      scope,
      recordId: record.id,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      target,
      container,
      scroller,
      viewportRect,
      groupRecords,
    };

    const onMove = (moveEvent: PointerEvent) => {
      const session = sessionRef.current;
      const pending = pendingRef.current;
      const activePointerId = session?.pointerId ?? pending?.pointerId;
      if (activePointerId !== undefined && moveEvent.pointerId !== activePointerId) return;

      const bounds = session?.viewportRect ?? pending?.viewportRect;
      const recordId = session?.recordId ?? pending?.recordId;
      if (bounds && recordId && optionsRef.current.canExternalDrag) {
        const outHorizontally = moveEvent.clientX < bounds.left - REORDER_OUTSIDE_TOLERANCE_PX
          || moveEvent.clientX > bounds.right + REORDER_OUTSIDE_TOLERANCE_PX;
        const winHeight = window.innerHeight || 0;
        const outWindow = moveEvent.clientY < 0 || (winHeight > 0 && moveEvent.clientY > winHeight);
        if (outHorizontally || outWindow) {
          scheduleClickSuppressionReset();
          cleanupDomAndTimers(sessionRef.current);
          optionsRef.current.onExternalDrag(recordId);
          return;
        }
      }

      if (pending) {
        if (Math.hypot(moveEvent.clientX - pending.startX, moveEvent.clientY - pending.startY) >= REORDER_DRAG_THRESHOLD_PX) {
          activatePending(pending, moveEvent.clientY);
        }
        return;
      }

      if (session) {
        session.pointerY = moveEvent.clientY;
        scheduleFrame();
      }
    };

    const onEnd = (endEvent: PointerEvent) => {
      const session = sessionRef.current;
      const pending = pendingRef.current;
      const activePointerId = session?.pointerId ?? pending?.pointerId;
      if (activePointerId !== undefined && endEvent.pointerId !== activePointerId) return;

      if (!session) {
        cleanupDomAndTimers(null);
        return;
      }
      scheduleClickSuppressionReset();
      session.pointerY = endEvent.clientY;
      runFrame();
      const anchors = computeReorderAnchors(session.ids, session.fromIndex, session.targetIndex);
      const { scope: commitScope, recordId } = session;
      cleanupDomAndTimers(session);
      if (anchors) {
        void optionsRef.current.onCommit(commitScope, recordId, anchors.beforeId, anchors.afterId);
      }
    };

    const onCancel = () => {
      if (sessionRef.current) scheduleClickSuppressionReset();
      cleanupDomAndTimers(sessionRef.current);
    };

    const onKeyDown = (keyEvent: KeyboardEvent) => {
      if (keyEvent.key === 'Escape' && sessionRef.current) {
        keyEvent.preventDefault();
        keyEvent.stopPropagation();
        scheduleClickSuppressionReset();
        cleanupDomAndTimers(sessionRef.current);
      }
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onEnd);
    window.addEventListener('pointercancel', onCancel);
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('blur', onCancel);

    listenersCleanupRef.current = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onEnd);
      window.removeEventListener('pointercancel', onCancel);
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('blur', onCancel);
    };
  }, [activatePending, cleanupDomAndTimers, clearClickSuppression, listRef, pinnedListRef, runFrame, scheduleClickSuppressionReset, scheduleFrame]);

  const consumeSuppressedClick = useCallback(() => {
    if (!suppressClickRef.current) return false;
    clearClickSuppression();
    return true;
  }, [clearClickSuppression]);

  const isReordering = useCallback(() => Boolean(sessionRef.current), []);

  return {
    activeDragId,
    handlePointerDown,
    consumeSuppressedClick,
    isReordering,
    syncVirtualWindow,
  };
}
