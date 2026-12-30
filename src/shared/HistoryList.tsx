import { useEffect, useId, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject, type UIEvent } from 'react';
import { detailPageScrollDirection } from './clipboardShortcuts';
import {
  buildOffsets,
  computeGlobalScrollbarMetrics,
  computeScrollTargetForIndex,
  computeVirtualWindow,
  DEFAULT_ROW_HEIGHT,
  findIndexAtOffset,
  fractionalIndexToOffset,
  offsetToFractionalIndex,
  ROW_GAP_PX,
  VIRTUALIZE_THRESHOLD,
  type VirtualScrollRange,
} from './virtualList';

export type { VirtualScrollRange };

export const DETAIL_PAGE_SCROLL_RATIO = 0.85;

export function scrollViewportPage(
  scroller: HTMLElement | null | undefined,
  direction: 'pageUp' | 'pageDown',
  fallback?: { height: number; content: number },
): boolean {
  if (!scroller) return false;
  const liveHeight = scroller.clientHeight || fallback?.height || 0;
  const liveContent = scroller.scrollHeight || fallback?.content || 0;
  const liveMax = Math.max(0, liveContent - liveHeight);
  if (liveMax <= 0) return false;
  const pageStep = Math.max(40, Math.round(liveHeight * DETAIL_PAGE_SCROLL_RATIO));
  const nextTop = Math.max(0, Math.min(liveMax, scroller.scrollTop + (direction === 'pageDown' ? pageStep : -pageStep)));
  scroller.scrollTo({ top: nextTop });
  return true;
}

export interface VirtualMetrics {
  virtualized: boolean;
  offsets: Float64Array | null;
  heights: ReadonlyMap<string, number>;
  fallbackHeight: number;
  itemsOffsetTop: number;
  ids: readonly string[];
}

export interface RowAnchor { id: string; offset: number; order: readonly string[] }
export interface HistoryListHandle {
  captureAnchor(): RowAnchor | null;
  restoreAnchor(anchor: RowAnchor): boolean;
  scrollToId: (id: string, behavior?: ScrollBehavior) => boolean;
  syncScroll: () => void;
  visibleStartId: () => string | null;
  getVirtualMetrics: () => VirtualMetrics;
}

export interface VirtualItemsConfig<T> {
  items: readonly T[];
  allItems?: readonly T[];
  itemKey: (item: T) => string;
  renderItem: (item: T, tabbable: boolean, detachedTop?: number) => ReactNode;
  estimateItemHeight?: (item: T) => number;
  tabStopId?: string;
  resetKey?: unknown;
  threshold?: number;
}

// Clip ordinary rows below the transparent pinned region; keep one full-height scrollbar.
export function HistoryList<T = never>({
  list,
  pinnedList,
  pinned,
  pinnedCount = pinned.length,
  children,
  virtualItems,
  virtualRange,
  handleRef,
  onNearEnd,
  onScroll,
  onScrollOwnerChange,
  activeDragId = null,
  onVirtualWindowSync,
  active = true,
  scrollOnly = false,
  shouldIgnorePageKey,
  contentKey,
  scrollLabel = 'Scroll records',
  pinnedLabel = 'Pinned records',
}: {
  list: RefObject<HTMLDivElement | null>;
  pinnedList: RefObject<HTMLDivElement | null>;
  pinned: ReactNode[];
  pinnedCount?: number;
  children?: ReactNode;
  virtualItems?: VirtualItemsConfig<T>;
  virtualRange?: VirtualScrollRange;
  handleRef?: RefObject<HistoryListHandle | null>;
  onNearEnd: (element: HTMLDivElement, itemsOffsetTop?: number) => void;
  onScroll?: () => void;
  onScrollOwnerChange?: () => void;
  activeDragId?: string | null;
  onVirtualWindowSync?: () => void;
  active?: boolean;
  scrollOnly?: boolean;
  shouldIgnorePageKey?: (event: KeyboardEvent) => boolean;
  contentKey?: string | number | boolean;
  scrollLabel?: string;
  pinnedLabel?: string;
}) {
  const listId = useId();
  const [scrollbarVisible, setScrollbarVisible] = useState(false);
  const idle = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const dragging = useRef(false);
  const focused = useRef(false);
  const enabled = useRef(active);
  enabled.current = active;
  const dragCleanup = useRef<(() => void) | undefined>(undefined);
  function showScrollbar() {
    if (!enabled.current) return;
    window.clearTimeout(idle.current);
    setScrollbarVisible(true);
    idle.current = window.setTimeout(() => {
      if (!dragging.current && !focused.current) setScrollbarVisible(false);
    }, 1000);
  }
  useEffect(() => () => { window.clearTimeout(idle.current); dragCleanup.current?.(); }, []);
  useLayoutEffect(() => {
    window.clearTimeout(idle.current);
    dragging.current = false; focused.current = false;
    dragCleanup.current?.();
    setScrollbarVisible(false);
  }, [active, virtualItems?.resetKey]);
  useLayoutEffect(() => () => { list.current = null; }, [list]);

  const viewport = useRef<HTMLDivElement>(null);
  const frame = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const itemsRef = useRef<HTMLDivElement>(null);
  const scrollbarRef = useRef<HTMLDivElement>(null);
  const thumbRef = useRef<HTMLSpanElement>(null);
  const scrollRef = useRef({ top: 0, height: 0, content: 0, track: 0, trackTop: 0, pinnedOffset: 0, overflow: false });
  const [layout, setLayout] = useState({ height: 0, track: 0, trackTop: 0, pinnedOffset: 0, overflow: false, hasScrollbar: false, windowTop: 0 });
  const heightsRef = useRef(new Map<string, number>());
  const [heightRevision, setHeightRevision] = useState(0);
  const resetKey = virtualItems?.resetKey;
  const previousResetKey = useRef(resetKey);
  if (previousResetKey.current !== resetKey) {
    previousResetKey.current = resetKey;
    heightsRef.current.clear();
  }

  const visibleList = virtualItems?.items;
  const itemKey = virtualItems?.itemKey;
  const estimateItemHeight = virtualItems?.estimateItemHeight;
  const virtualThreshold = virtualItems?.threshold ?? VIRTUALIZE_THRESHOLD;
  const ids = useMemo(
    () => (visibleList && itemKey ? visibleList.map(itemKey) : []),
    [visibleList, itemKey],
  );
  const idToIndex = useMemo(() => {
    const map = new Map<string, number>();
    for (let i = 0; i < ids.length; i += 1) map.set(ids[i], i);
    return map;
  }, [ids]);

  const fallbackHeight = DEFAULT_ROW_HEIGHT;
  const estimatedHeights = useMemo(
    () => (visibleList && estimateItemHeight ? visibleList.map(estimateItemHeight) : undefined),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [visibleList, estimateItemHeight, resetKey],
  );
  const hasRemoteRange = Boolean(virtualRange && (virtualRange.hasMore || virtualRange.hasNewer));
  const memoizedOffsets = useMemo(
    () => (virtualItems && (ids.length > virtualThreshold || hasRemoteRange)
      ? buildOffsets(ids, heightsRef.current, fallbackHeight, estimatedHeights)
      : null),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [Boolean(virtualItems), ids, heightRevision, estimatedHeights, virtualThreshold, hasRemoteRange],
  );
  const itemsOffsetTop = layout.pinnedOffset;
  const relativeScrollTop = Math.max(0, layout.windowTop - itemsOffsetTop);
  const virtual = useMemo(() => (virtualItems
    ? computeVirtualWindow({
      ids,
      heights: heightsRef.current,
      offsets: memoizedOffsets,
      fallbackHeight,
      estimatedHeights,
      scrollTop: relativeScrollTop,
      viewportHeight: layout.height,
      threshold: virtualThreshold,
    })
    : { virtualized: false, start: 0, end: 0, visibleStart: 0, paddingTop: 0, paddingBottom: 0, totalHeight: 0 }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  ), [Boolean(virtualItems), ids, memoizedOffsets, estimatedHeights, relativeScrollTop, layout.height, virtualThreshold]);
  const virtualMetaRef = useRef({
    hasVirtual: Boolean(virtualItems),
    ids,
    offsets: memoizedOffsets,
    fallbackHeight,
    estimatedHeights,
    threshold: virtualThreshold,
    virtual,
  });
  virtualMetaRef.current = {
    hasVirtual: Boolean(virtualItems),
    ids,
    offsets: memoizedOffsets,
    fallbackHeight,
    estimatedHeights,
    threshold: virtualThreshold,
    virtual,
  };
  const virtualRangeRef = useRef(virtualRange);
  virtualRangeRef.current = virtualRange;
  const dragOverrideRef = useRef<{ translateY: number; targetGlobalIndex: number } | null>(null);
  useLayoutEffect(() => {
    dragOverrideRef.current = null;
  }, [active, resetKey]);
  const contentPaddingRef = useRef(0);
  const contentPaddingTopRef = useRef(0);
  const lastScrollbarDomRef = useRef({ max: -1, now: -1, thumbSize: -1, translateY: -1, trackTop: -1 });

  function syncContentPadding() {
    if (!content.current) {
      contentPaddingRef.current = 0;
      contentPaddingTopRef.current = 0;
      return;
    }
    const style = getComputedStyle(content.current);
    const top = parseFloat(style.paddingTop) || 0;
    const bottom = parseFloat(style.paddingBottom) || 0;
    contentPaddingTopRef.current = top;
    contentPaddingRef.current = top + bottom;
  }

  function computeScrollbarMetrics(
    metrics: typeof scrollRef.current,
    offsets: Float64Array | null,
    range: VirtualScrollRange | undefined = virtualRangeRef.current,
  ) {
    return computeGlobalScrollbarMetrics({
      top: metrics.top,
      height: metrics.height,
      content: metrics.content,
      track: metrics.track,
      pinnedOffset: metrics.pinnedOffset,
      overflow: metrics.overflow,
      offsets,
      virtualRange: range,
    });
  }

  function syncScrollbarDom(metrics: typeof scrollRef.current) {
    const computed = computeScrollbarMetrics(metrics, virtualMetaRef.current.offsets);
    const thumbSize = computed.thumbSize;
    const override = dragOverrideRef.current;
    const translateY = computed.useGlobal && override
      ? Math.max(0, Math.min(Math.max(0, metrics.track - thumbSize), override.translateY))
      : computed.translateY;
    const roundedMax = computed.max;
    const roundedNow = computed.now;
    const prev = lastScrollbarDomRef.current;
    if (scrollbarRef.current) {
      if (prev.trackTop !== metrics.trackTop) {
        scrollbarRef.current.style.top = metrics.trackTop > 0 ? `${metrics.trackTop}px` : '';
        prev.trackTop = metrics.trackTop;
      }
      if (prev.max !== roundedMax) {
        scrollbarRef.current.setAttribute('aria-valuemax', String(roundedMax));
        prev.max = roundedMax;
      }
      if (prev.now !== roundedNow) {
        scrollbarRef.current.setAttribute('aria-valuenow', String(roundedNow));
        prev.now = roundedNow;
      }
    }
    if (thumbRef.current) {
      if (prev.thumbSize !== thumbSize) {
        thumbRef.current.style.height = `${thumbSize}px`;
        prev.thumbSize = thumbSize;
      }
      if (prev.translateY !== translateY) {
        thumbRef.current.style.transform = `translateY(${translateY}px)`;
        prev.translateY = translateY;
      }
    }
  }

  function measure() {
    const currentOverflow = scrollRef.current.overflow;
    const element = currentOverflow ? frame.current : content.current;
    list.current = element;
    if (!element) return;
    const height = viewport.current?.clientHeight ?? 0;
    // A hidden WebView can report zero geometry; keep its last measured row window.
    if (!height && !element.clientHeight) return;
    const pinnedHeight = pinnedList.current?.offsetHeight ?? 0;
    let overflow = currentOverflow;
    if (height > 0) {
      if (pinnedHeight > 0) {
        const minUnpinned = Math.max(contentPaddingRef.current, Math.min(96, Math.floor(height * 0.3)));
        overflow = pinnedHeight + minUnpinned >= height;
      } else overflow = false;
    }
    const maxTop = Math.max(0, element.scrollHeight - element.clientHeight);
    const trackTop = !overflow && pinnedHeight > 0 ? pinnedHeight + contentPaddingTopRef.current : 0;
    const fullTrack = height || element.clientHeight;
    const next = {
      top: Math.max(0, Math.min(maxTop, element.scrollTop)),
      height: element.clientHeight,
      content: element.scrollHeight,
      track: Math.max(0, fullTrack - trackTop),
      trackTop,
      pinnedOffset: overflow ? pinnedHeight : 0,
      overflow,
    };
    scrollRef.current = next;

    const range = virtualRangeRef.current;
    const hasScrollbar = maxTop > 0 || Boolean(range && !overflow && (range.hasMore || range.hasNewer));
    const meta = virtualMetaRef.current;
    let nextWindowTop = next.top;
    let windowChanged = false;
    if (meta.hasVirtual) {
      const candidate = computeVirtualWindow({
        ids: meta.ids,
        heights: heightsRef.current,
        offsets: meta.offsets,
        fallbackHeight: meta.fallbackHeight,
        estimatedHeights: meta.estimatedHeights,
        scrollTop: Math.max(0, next.top - next.pinnedOffset),
        viewportHeight: next.height,
        threshold: meta.threshold,
      });
      windowChanged = candidate.virtualized !== meta.virtual.virtualized
        || candidate.start !== meta.virtual.start
        || candidate.end !== meta.virtual.end
        || candidate.visibleStart !== meta.virtual.visibleStart;
    }
    syncScrollbarDom(next);
    setLayout((old) => {
      if (
        old.height === next.height
        && old.track === next.track
        && old.trackTop === next.trackTop
        && old.pinnedOffset === next.pinnedOffset
        && old.overflow === next.overflow
        && old.hasScrollbar === hasScrollbar
        && !windowChanged
      ) {
        return old;
      }
      if (!windowChanged) nextWindowTop = old.windowTop;
      return {
        height: next.height,
        track: next.track,
        trackTop: next.trackTop,
        pinnedOffset: next.pinnedOffset,
        overflow: next.overflow,
        hasScrollbar,
        windowTop: nextWindowTop,
      };
    });
  }
  const measureRef = useRef(measure);
  measureRef.current = measure;

  function measureRenderedRows() {
    if (!virtualItems || !itemsRef.current || ids.length === 0) return;
    const container = itemsRef.current;
    const scroller = list.current;
    const rows = container.querySelectorAll<HTMLElement>(':scope > .history-row:not([hidden])');
    if (rows.length === 0) return;
    const offsets = virtual.virtualized
      ? (memoizedOffsets ?? buildOffsets(ids, heightsRef.current, fallbackHeight, estimatedHeights))
      : null;
    let changed = false;
    let scrollCorrection = 0;
    for (const row of rows) {
      const id = row.dataset.recordId;
      if (!id) continue;
      const index = idToIndex.get(id);
      if (index === undefined) continue;
      const rawHeight = row.offsetHeight;
      if (rawHeight <= 0) continue;
      const measured = rawHeight + (index < ids.length - 1 ? ROW_GAP_PX : 0);
      const previous = heightsRef.current.get(id);
      const effectivePrevious = previous ?? estimatedHeights?.[index] ?? fallbackHeight;
      if (previous === undefined || Math.abs(measured - previous) >= 0.5) {
        if (offsets && !dragging.current && scroller && scroller.scrollTop > 0 && (itemsOffsetTop + offsets[index]) < scroller.scrollTop) {
          scrollCorrection += measured - effectivePrevious;
        }
        heightsRef.current.set(id, measured);
        changed = true;
      }
    }
    if (heightsRef.current.size > Math.max(2000, ids.length * 2)) {
      for (const key of heightsRef.current.keys()) {
        if (!idToIndex.has(key)) heightsRef.current.delete(key);
      }
    }
    if (scrollCorrection !== 0 && scroller) {
      scroller.scrollTop = Math.max(0, scroller.scrollTop + scrollCorrection);
    }
    if (changed) {
      setHeightRevision((value) => value + 1);
      measureRef.current();
    }
  }
  const measureRowsRef = useRef(measureRenderedRows);
  measureRowsRef.current = measureRenderedRows;

  // Virtual offsets position an unmounted target; once mounted, use its actual pixel edge.
  const settleAnchor = useRef<{ anchor: RowAnchor; top: number } | null>(null);
  function correctMountedAnchor(scroller: HTMLElement, anchor: RowAnchor) {
    const rows = itemsRef.current?.querySelectorAll<HTMLElement>(':scope > .history-row:not([hidden])');
    if (!rows) return false;
    for (const row of rows) {
      if (row.dataset.recordId !== anchor.id) continue;
      const rect = row.getBoundingClientRect();
      if (!rect.height) return false;
      scroller.scrollTop += rect.top - scroller.getBoundingClientRect().top + anchor.offset;
      return true;
    }
    return false;
  }
  useLayoutEffect(() => {
    const pending = settleAnchor.current;
    const scroller = list.current;
    if (!pending || !scroller) return;
    settleAnchor.current = null;
    if (Math.abs(scroller.scrollTop - pending.top) < 1 && correctMountedAnchor(scroller, pending.anchor)) measureRef.current();
  });
  useImperativeHandle(handleRef, () => ({
    captureAnchor() {
      const scroller = list.current;
      if (!scroller || !ids.length || scroller.scrollTop < itemsOffsetTop) return null;
      const offsets = memoizedOffsets ?? buildOffsets(ids, heightsRef.current, fallbackHeight);
      const edge = scroller.getBoundingClientRect().top;
      const origin = itemsRef.current?.getBoundingClientRect();
      const rows = itemsRef.current?.querySelectorAll<HTMLElement>(':scope > .history-row:not([hidden])');
      if (rows) for (const row of rows) {
        const rect = row.getBoundingClientRect();
        if (rect.height && rect.bottom > edge && rect.top <= Math.max(edge, origin?.top ?? edge) + ROW_GAP_PX && row.dataset.recordId) {
          return { id: row.dataset.recordId, offset: edge - rect.top, order: ids };
        }
      }
      // A scroll event can precede the React commit that mounts its new virtual rows.
      // Use the live items origin (including container padding), not the previous DOM slice.
      const relative = origin?.height ? edge - origin.top : scroller.scrollTop - itemsOffsetTop;
      const index = findIndexAtOffset(offsets, relative);
      return { id: ids[index], offset: relative - offsets[index], order: ids };
    },
    restoreAnchor(anchor) {
      let index = idToIndex.get(anchor.id);
      if (index === undefined) {
        const old = anchor.order.indexOf(anchor.id);
        for (let d = 1; old >= 0 && d < anchor.order.length && index === undefined; d++) {
          index = idToIndex.get(anchor.order[old + d]) ?? idToIndex.get(anchor.order[old - d]);
        }
        if (index === undefined) return false;
        anchor = { ...anchor, id: ids[index], offset: Math.min(anchor.offset, (heightsRef.current.get(ids[index]) ?? fallbackHeight) - 1) };
      }
      const scroller = list.current;
      if (!scroller) return false;
      const offsets = memoizedOffsets ?? buildOffsets(ids, heightsRef.current, fallbackHeight);
      if (!correctMountedAnchor(scroller, anchor)) {
        const rect = itemsRef.current?.getBoundingClientRect();
        const origin = rect?.height ? scroller.scrollTop + rect.top - scroller.getBoundingClientRect().top : itemsOffsetTop;
        scroller.scrollTop = origin + offsets[index] + anchor.offset;
        settleAnchor.current = { anchor, top: scroller.scrollTop };
      }
      measureRef.current();
      return true;
    },
    scrollToId(id: string, behavior: ScrollBehavior = 'instant') {
      if (!virtualItems || !virtual.virtualized) return false;
      const index = idToIndex.get(id);
      const scroller = list.current;
      if (index === undefined || !scroller) return false;
      const offsets = memoizedOffsets ?? buildOffsets(ids, heightsRef.current, fallbackHeight);
      const target = computeScrollTargetForIndex(offsets, index, scroller.scrollTop, scroller.clientHeight, itemsOffsetTop);
      if (target !== null) {
        scroller.scrollTo({ top: target, behavior });
        measureRef.current();
      } else if (Math.abs(scroller.scrollTop - scrollRef.current.top) >= 0.5 || index < virtual.start || index >= virtual.end) {
        measureRef.current();
      }
      return true;
    },
    syncScroll() {
      measureRef.current();
    },
    visibleStartId() {
      const scroller = list.current;
      if (!scroller) return null;
      const scrollTop = scroller.scrollTop;
      if (itemsOffsetTop > 0 && scrollTop < itemsOffsetTop && pinnedList.current) {
        const pinnedRows = pinnedList.current.querySelectorAll<HTMLElement>('.history-row:not([hidden])');
        for (const row of pinnedRows) {
          if (row.offsetTop + row.offsetHeight > scrollTop && row.dataset.recordId) {
            return row.dataset.recordId;
          }
        }
        const firstPinned = pinnedRows[0]?.dataset.recordId;
        if (firstPinned) return firstPinned;
      }
      if (virtualItems && ids.length > virtualThreshold) {
        const offsets = memoizedOffsets ?? buildOffsets(ids, heightsRef.current, fallbackHeight);
        const index = findIndexAtOffset(offsets, Math.max(0, scrollTop - itemsOffsetTop));
        return ids[Math.min(ids.length - 1, Math.max(0, index))] ?? null;
      }
      const rows = scroller.querySelectorAll<HTMLElement>('.history-items > .history-row:not([hidden])');
      for (const row of rows) {
        if (row.offsetTop + row.offsetHeight > scrollTop && row.dataset.recordId) {
          return row.dataset.recordId;
        }
      }
      return rows[0]?.dataset.recordId ?? null;
    },
    getVirtualMetrics() {
      const offsets = virtualItems && virtual.virtualized
        ? (memoizedOffsets ?? buildOffsets(ids, heightsRef.current, fallbackHeight))
        : null;
      return {
        virtualized: virtual.virtualized,
        offsets,
        heights: heightsRef.current,
        fallbackHeight,
        itemsOffsetTop,
        ids,
      };
    },
  }), [virtualItems, virtual.virtualized, virtual.start, virtual.end, idToIndex, ids, memoizedOffsets, fallbackHeight, virtualThreshold, itemsOffsetTop, list, pinnedList]);

  const rowMeasureRafRef = useRef<number | null>(null);
  const rowSettleTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const layoutResizeRafRef = useRef<number | null>(null);

  function hasAnimatingRow() {
    return Boolean(
      itemsRef.current?.hasAttribute('data-reordering')
      || pinnedList.current?.hasAttribute('data-reordering')
      || itemsRef.current?.querySelector('[data-animating="true"]'),
    );
  }

  function cancelPendingRowMeasure() {
    if (rowMeasureRafRef.current !== null && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(rowMeasureRafRef.current);
    }
    rowMeasureRafRef.current = null;
    if (rowSettleTimerRef.current !== null) {
      clearTimeout(rowSettleTimerRef.current);
      rowSettleTimerRef.current = null;
    }
  }

  function flushOrDeferRowMeasure() {
    if (hasAnimatingRow()) {
      if (rowSettleTimerRef.current === null) {
        rowSettleTimerRef.current = setTimeout(() => {
          rowSettleTimerRef.current = null;
          flushOrDeferRowMeasure();
        }, 40);
      }
      return;
    }
    if (rowSettleTimerRef.current !== null) {
      clearTimeout(rowSettleTimerRef.current);
      rowSettleTimerRef.current = null;
    }
    measureRowsRef.current();
  }

  function scheduleRowMeasure() {
    if (rowMeasureRafRef.current !== null) return;
    if (typeof requestAnimationFrame === 'function') {
      rowMeasureRafRef.current = requestAnimationFrame(() => {
        rowMeasureRafRef.current = null;
        flushOrDeferRowMeasure();
      });
    } else {
      flushOrDeferRowMeasure();
    }
  }

  const scheduleRowMeasureRef = useRef(scheduleRowMeasure);
  scheduleRowMeasureRef.current = scheduleRowMeasure;
  const cancelPendingRowMeasureRef = useRef(cancelPendingRowMeasure);
  cancelPendingRowMeasureRef.current = cancelPendingRowMeasure;

  useLayoutEffect(() => {
    syncContentPadding();
    const owner = layout.overflow ? frame.current : content.current;
    if (owner && list.current && owner !== list.current) {
      owner.scrollTop = scrollRef.current.top;
      list.current = owner;
      onScrollOwnerChange?.();
    }
    if (!layout.overflow && frame.current) frame.current.scrollTop = 0;
    if (layout.overflow && content.current) content.current.scrollTop = 0;
  }, [active, layout.overflow, resetKey, scrollOnly]);

  useLayoutEffect(() => {
    measureRef.current();
    if (!scrollOnly) measureRowsRef.current();
  }, [active, layout.overflow, visibleList, ids, virtual.start, virtual.end, virtual.virtualized, pinnedCount, resetKey, contentKey, scrollOnly, virtualRange?.totalCount, virtualRange?.windowStartIndex, virtualRange?.hasMore, virtualRange?.hasNewer]);

  useLayoutEffect(() => {
    const override = dragOverrideRef.current;
    const scroller = list.current;
    const offsetsForJump = memoizedOffsetsRef.current;
    if (!override || !scroller || !offsetsForJump || offsetsForJump.length <= 1) return;
    const loadedCount = offsetsForJump.length - 1;
    const aboveCount = virtualRange?.hasNewer ? Math.max(1, virtualRange.windowStartIndex) : 0;
    if (override.targetGlobalIndex >= aboveCount && override.targetGlobalIndex <= aboveCount + loadedCount) {
      const liveMax = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
      const localMaxTopIndex = offsetToFractionalIndex(offsetsForJump, Math.max(0, liveMax - scrollRef.current.pinnedOffset));
      const clampedLocalIdx = Math.max(0, Math.min(localMaxTopIndex, override.targetGlobalIndex - aboveCount));
      const targetScrollTop = Math.max(0, Math.min(liveMax, scrollRef.current.pinnedOffset + fractionalIndexToOffset(offsetsForJump, clampedLocalIdx)));
      if (!dragging.current) dragOverrideRef.current = null;
      scroller.scrollTo({ top: targetScrollTop });
      measureRef.current();
    }
  }, [ids, virtualRange?.windowStartIndex, virtualRange?.hasNewer, virtualRange?.hasMore]);

  useLayoutEffect(() => {
    syncContentPadding();
    const observer = new ResizeObserver(() => {
      if (layoutResizeRafRef.current !== null) return;
      const run = () => {
        layoutResizeRafRef.current = null;
        syncContentPadding();
        measureRef.current();
        if (!hasAnimatingRow()) {
          measureRowsRef.current();
        } else {
          scheduleRowMeasureRef.current();
        }
      };
      if (typeof requestAnimationFrame === 'function') {
        layoutResizeRafRef.current = requestAnimationFrame(run);
      } else {
        run();
      }
    });
    for (const element of [viewport.current, frame.current, content.current, pinnedList.current, itemsRef.current]) {
      if (element) observer.observe(element);
    }
    return () => {
      observer.disconnect();
      if (layoutResizeRafRef.current !== null && typeof cancelAnimationFrame === 'function') {
        cancelAnimationFrame(layoutResizeRafRef.current);
      }
      layoutResizeRafRef.current = null;
    };
  }, [active, layout.overflow]);

  const rowObserverRef = useRef<ResizeObserver | null>(null);
  const observedRowsRef = useRef<Set<HTMLElement>>(new Set());
  useEffect(() => () => {
    rowObserverRef.current?.disconnect();
    rowObserverRef.current = null;
    observedRowsRef.current.clear();
    cancelPendingRowMeasureRef.current();
  }, []);
  useLayoutEffect(() => {
    if (!virtualItems || !itemsRef.current) {
      if (rowObserverRef.current) {
        rowObserverRef.current.disconnect();
        rowObserverRef.current = null;
        observedRowsRef.current.clear();
      }
      cancelPendingRowMeasureRef.current();
      return;
    }
    if (!rowObserverRef.current) {
      rowObserverRef.current = new ResizeObserver(() => scheduleRowMeasureRef.current());
    }
    const observer = rowObserverRef.current;
    const observed = observedRowsRef.current;
    const currentRows = new Set(itemsRef.current.querySelectorAll<HTMLElement>(':scope > .history-row:not([hidden]):not([data-drag-detached])'));
    for (const oldRow of observed) {
      if (!currentRows.has(oldRow)) {
        observer.unobserve(oldRow);
        observed.delete(oldRow);
      }
    }
    for (const row of currentRows) {
      if (!observed.has(row)) {
        observer.observe(row);
        observed.add(row);
      }
    }
  }, [virtualItems !== undefined, virtual.virtualized, virtual.start, virtual.end, visibleList]);

  useLayoutEffect(() => {
    if (activeDragId) onVirtualWindowSync?.();
  }, [activeDragId, virtual.start, virtual.end, virtual.virtualized, ids, onVirtualWindowSync]);

  const memoizedOffsetsRef = useRef(memoizedOffsets);
  memoizedOffsetsRef.current = memoizedOffsets;
  const metrics = scrollRef.current;
  const scrollbarMetrics = computeScrollbarMetrics(metrics, memoizedOffsets, virtualRange);
  const maximum = scrollbarMetrics.max;
  const thumb = scrollbarMetrics.thumbSize;
  const effectiveTranslateY = scrollbarMetrics.useGlobal && dragOverrideRef.current
    ? Math.max(0, Math.min(Math.max(0, metrics.track - thumb), dragOverrideRef.current.translateY))
    : scrollbarMetrics.translateY;
  function move(top: number) {
    const liveMax = Math.max(0, scrollRef.current.content - scrollRef.current.height);
    list.current?.scrollTo({ top: Math.max(0, Math.min(liveMax, top)) });
  }
  function handleScroll(event: UIEvent<HTMLDivElement>) {
    if (event.currentTarget !== list.current) return;
    // Read-phase listeners run before measure() mutates scrollbar styles to avoid forced reflow.
    if (active) { onScroll?.(); onNearEnd(event.currentTarget, scrollRef.current.pinnedOffset); }
    measure();
  }

  const retainAllItems = virtualItems?.allItems !== undefined
    && virtualItems.allItems.length <= virtualThreshold;
  const visibleItems = virtual.virtualized ? virtualItems?.items.slice(virtual.start, virtual.end) : virtualItems?.items;
  let tabStopId = virtualItems?.tabStopId;
  if (tabStopId && virtualItems && virtual.virtualized && visibleItems?.length
    && !visibleItems.some((item) => virtualItems.itemKey(item) === tabStopId)) {
    tabStopId = ids[virtual.visibleStart];
  }
  let renderedItems = virtualItems && (virtual.virtualized || !retainAllItems ? visibleItems : virtualItems.allItems)
    ?.map((item) => virtualItems.renderItem(item, virtualItems.itemKey(item) === tabStopId));
  if (virtualItems && virtual.virtualized && activeDragId && renderedItems) {
    const dragIndex = idToIndex.get(activeDragId);
    if (dragIndex !== undefined && (dragIndex < virtual.start || dragIndex >= virtual.end)) {
      const offsets = memoizedOffsets ?? buildOffsets(ids, heightsRef.current, fallbackHeight);
      const dragItem = virtualItems.items[dragIndex];
      if (dragItem !== undefined) {
        const detachedNode = virtualItems.renderItem(dragItem, activeDragId === tabStopId, offsets[dragIndex]);
        renderedItems = dragIndex < virtual.start
          ? [detachedNode, ...renderedItems]
          : [...renderedItems, detachedNode];
      }
    }
  }

  return <div ref={viewport} className="history-viewport" onWheel={(event) => {
    if (!dragging.current) dragOverrideRef.current = null;
    showScrollbar();
    if (!layout.overflow && pinnedList.current?.contains(event.target as Node) && list.current) {
      list.current.scrollTop += event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? list.current.clientHeight : 1);
    }
  }} onTouchMove={() => { if (!dragging.current) dragOverrideRef.current = null; showScrollbar(); }} onKeyDownCapture={(event) => {
    if (event.nativeEvent.isComposing) return;
    const matchesScrollKey = scrollOnly
      ? detailPageScrollDirection(event) !== null && !shouldIgnorePageKey?.(event.nativeEvent)
      : !event.altKey && !event.ctrlKey && !event.metaKey && (event.key === 'ArrowDown' || event.key === 'ArrowUp');
    if (matchesScrollKey) {
      if (!dragging.current) dragOverrideRef.current = null;
      showScrollbar();
    }
  }} onKeyDown={(event) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === 'Home' || event.key === 'End') {
      event.preventDefault();
      return;
    }
    if (!scrollOnly || event.defaultPrevented) return;
    const direction = detailPageScrollDirection(event);
    if (!direction || shouldIgnorePageKey?.(event.nativeEvent)) return;
    const target = event.target;
    if (target instanceof Element && target.closest('input, textarea, select, [contenteditable="true"], [role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"], [role="scrollbar"]')) return;
    event.preventDefault();
    if (scrollViewportPage(list.current, direction, scrollRef.current)) {
      showScrollbar();
    }
  }}>
    <div ref={frame} id={layout.overflow ? listId : undefined} className={`history-list-frame${layout.overflow ? ' history-list' : ''}`} data-overflow={layout.overflow} onScroll={handleScroll}>
      <div ref={pinnedList} className={`history-pinned${pinnedCount ? '' : ' empty'}`} data-overflow={layout.overflow} role={pinnedCount ? 'region' : undefined} aria-label={pinnedCount ? pinnedLabel : undefined}>{pinned}</div>
      <div ref={content} id={layout.overflow ? undefined : listId} className={`history-unpinned${layout.overflow ? '' : ' history-list'}`} onScroll={handleScroll}>
        <div
          ref={itemsRef}
          className="history-items"
          data-virtualized={virtual.virtualized || undefined}
          data-loaded-count={virtualItems ? ids.length : undefined}
          style={virtual.virtualized ? { paddingTop: virtual.paddingTop, paddingBottom: virtual.paddingBottom } : undefined}
        >
          {renderedItems}
          {children}
        </div>
      </div>
    </div>
    {layout.hasScrollbar && <div ref={scrollbarRef} className={`history-scrollbar${scrollbarVisible ? ' visible' : ''}`} style={layout.trackTop > 0 ? { top: layout.trackTop } : undefined} onPointerMove={() => { if (!scrollOnly || scrollbarVisible) showScrollbar(); }} onFocus={() => { focused.current = true; showScrollbar(); }} onBlur={() => { focused.current = false; if (!scrollOnly || scrollbarVisible) showScrollbar(); }} role="scrollbar" aria-label={scrollLabel} aria-controls={listId} aria-orientation="vertical" aria-valuemin={0} aria-valuemax={maximum} aria-valuenow={scrollbarMetrics.now} tabIndex={virtualItems ? -1 : 0}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        const plain = !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
        if (plain && (event.key === 'Home' || event.key === 'End')) {
          event.preventDefault();
          event.stopPropagation();
          return;
        }
        const live = scrollRef.current;
        if (scrollOnly) {
          const direction = detailPageScrollDirection(event);
          if (!direction || shouldIgnorePageKey?.(event.nativeEvent)) {
            if (plain && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
              event.preventDefault();
              event.stopPropagation();
            }
            return;
          }
          const pageStep = Math.max(40, Math.round(live.height * DETAIL_PAGE_SCROLL_RATIO));
          showScrollbar();
          event.preventDefault();
          event.stopPropagation();
          move(live.top + (direction === 'pageDown' ? pageStep : -pageStep));
          return;
        }
        if (!plain) return;
        if (event.key === 'PageDown' || event.key === 'PageUp') {
          event.preventDefault();
          event.stopPropagation();
          return;
        }
        const delta = event.key === 'ArrowDown' ? 40 : event.key === 'ArrowUp' ? -40 : 0;
        if (delta) { showScrollbar(); event.preventDefault(); event.stopPropagation(); move(live.top + delta); }
      }} onPointerDown={(event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        dragging.current = true; showScrollbar();
        const live = scrollRef.current;
        const startMetrics = computeScrollbarMetrics(live, memoizedOffsetsRef.current);
        const track = event.currentTarget;
        track.setPointerCapture(event.pointerId);
        const startY = event.clientY;
        const onThumb = (event.target as HTMLElement).classList.contains('history-scrollbar-thumb');
        const applyGlobalTrackPosition = (desiredTranslateY: number) => {
          const currentLive = scrollRef.current;
          const currentOffsets = memoizedOffsetsRef.current;
          const currentRange = virtualRangeRef.current;
          const currentMetrics = computeScrollbarMetrics(currentLive, currentOffsets, currentRange);
          const currentTravel = Math.max(0, currentLive.track - currentMetrics.thumbSize);
          const clampedY = Math.max(0, Math.min(currentTravel, desiredTranslateY));
          if (!currentMetrics.useGlobal || !currentOffsets) {
            const localMax = Math.max(0, currentLive.content - currentLive.height);
            const frac = currentTravel > 0 ? clampedY / currentTravel : 0;
            dragOverrideRef.current = null;
            move(frac * localMax);
            return;
          }
          const frac = currentTravel > 0 ? clampedY / currentTravel : 0;
          const targetGlobalIndex = frac * currentMetrics.maxGlobalRow;
          const loadedEndIndex = currentMetrics.aboveCount + currentMetrics.localMaxTopIndex;
          if (targetGlobalIndex >= currentMetrics.aboveCount && targetGlobalIndex <= loadedEndIndex) {
            dragOverrideRef.current = null;
            const localOffset = fractionalIndexToOffset(currentOffsets, targetGlobalIndex - currentMetrics.aboveCount);
            move(currentLive.pinnedOffset + localOffset);
            return;
          }
          dragOverrideRef.current = { translateY: clampedY, targetGlobalIndex };
          if (thumbRef.current) {
            thumbRef.current.style.transform = `translateY(${clampedY}px)`;
            lastScrollbarDomRef.current.translateY = clampedY;
          }
          const seekOffset = Math.max(0, Math.min(currentMetrics.totalLogicalRows - 1, Math.round(targetGlobalIndex)));
          currentRange?.onJumpToIndex?.(seekOffset);
        };
        const liveMax = Math.max(0, live.content - live.height);
        const liveThumb = startMetrics.thumbSize;
        const liveTravel = Math.max(0, live.track - liveThumb);
        const rawPointerOffset = onThumb ? 0 : event.clientY - track.getBoundingClientRect().top - liveThumb / 2;
        const startTranslateY = onThumb
          ? (dragOverrideRef.current?.translateY ?? startMetrics.translateY)
          : Math.max(0, Math.min(liveTravel, rawPointerOffset));
        const startTop = onThumb ? live.top : Math.max(0, Math.min(liveMax, rawPointerOffset / Math.max(1, liveTravel) * liveMax));
        if (startMetrics.useGlobal) {
          if (!onThumb) applyGlobalTrackPosition(startTranslateY);
        } else {
          dragOverrideRef.current = null;
          move(startTop);
        }
        const drag = (next: PointerEvent) => {
          if (next.pointerId !== event.pointerId) return;
          showScrollbar();
          const currentRange = virtualRangeRef.current;
          if (startMetrics.useGlobal || (currentRange && !scrollRef.current.overflow && (currentRange.hasMore || currentRange.hasNewer))) {
            applyGlobalTrackPosition(startTranslateY + (next.clientY - startY));
          } else {
            const currentLive = scrollRef.current;
            const currentMax = Math.max(0, currentLive.content - currentLive.height);
            const currentThumb = Math.min(currentLive.track, Math.max(24, currentLive.track * currentLive.height / Math.max(1, currentLive.content)));
            const currentTravel = Math.max(1, currentLive.track - currentThumb);
            move(startTop + (next.clientY - startY) / currentTravel * currentMax);
          }
        };
        const cleanup = () => { track.removeEventListener('pointermove', drag); track.removeEventListener('lostpointercapture', end); dragCleanup.current = undefined; };
        const end = () => { dragging.current = false; showScrollbar(); cleanup(); };
        track.addEventListener('pointermove', drag);
        track.addEventListener('lostpointercapture', end);
        dragCleanup.current = cleanup;
      }}><span ref={thumbRef} className="history-scrollbar-thumb" style={{ height: thumb, transform: `translateY(${effectiveTranslateY}px)` }} /></div>}
  </div>;
}
