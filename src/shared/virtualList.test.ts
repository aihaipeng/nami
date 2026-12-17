// @vitest-environment jsdom
import { createElement, createRef } from 'react';
import { act, render } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { HistoryList, type HistoryListHandle } from './HistoryList';
import {
  averageRowHeight,
  buildOffsets,
  computeGlobalScrollbarMetrics,
  computeScrollTargetForIndex,
  computeVirtualWindow,
  DEFAULT_ROW_HEIGHT,
  findIndexAtOffset,
  fractionalIndexToOffset,
  offsetToFractionalIndex,
  VIRTUALIZE_THRESHOLD,
} from './virtualList';

describe('virtualList', () => {
  it('retains small lists and bounds the first slice of an unmeasured deep list', () => {
    const ids = Array.from({ length: VIRTUALIZE_THRESHOLD }, (_, i) => `row-${i}`);
    const heights = new Map<string, number>();
    expect(computeVirtualWindow({ ids, heights, scrollTop: 0, viewportHeight: 400 })).toEqual({
      virtualized: false,
      start: 0,
      end: VIRTUALIZE_THRESHOLD,
      visibleStart: 0,
      paddingTop: 0,
      paddingBottom: 0,
      totalHeight: 0,
    });

    const deepIds = Array.from({ length: VIRTUALIZE_THRESHOLD + 50 }, (_, i) => `row-${i}`);
    const first = computeVirtualWindow({ ids: deepIds, heights, scrollTop: 0, viewportHeight: 0 });
    expect(first.virtualized).toBe(true);
    expect(first.start).toBe(0);
    expect(first.end).toBeGreaterThan(0);
    expect(first.end).toBeLessThan(VIRTUALIZE_THRESHOLD);
    expect(first.paddingBottom).toBe((deepIds.length - first.end) * DEFAULT_ROW_HEIGHT);
  });

  it('windows deep variable-height lists accurately with bounded DOM slice and exact total height', () => {
    const ids = Array.from({ length: 500 }, (_, i) => `row-${i}`);
    const heights = new Map<string, number>();
    for (let i = 0; i < ids.length; i += 1) {
      heights.set(ids[i], i % 5 === 0 ? 110 : 60);
    }
    const offsets = buildOffsets(ids, heights, DEFAULT_ROW_HEIGHT);
    const totalHeight = offsets[ids.length];

    const topWindow = computeVirtualWindow({ ids, heights, scrollTop: 0, viewportHeight: 400 });
    expect(topWindow.virtualized).toBe(true);
    expect(topWindow.start).toBe(0);
    expect(topWindow.end).toBeLessThan(40);
    expect(topWindow.paddingTop).toBe(0);
    expect(topWindow.paddingTop + (offsets[topWindow.end] - offsets[topWindow.start]) + topWindow.paddingBottom).toBe(totalHeight);

    const midScroll = offsets[250];
    const midWindow = computeVirtualWindow({ ids, heights, scrollTop: midScroll, viewportHeight: 400 });
    expect(midWindow.virtualized).toBe(true);
    expect(midWindow.start).toBeLessThan(250);
    expect(midWindow.visibleStart).toBe(250);
    expect(midWindow.end).toBeGreaterThan(255);
    expect(midWindow.end - midWindow.start).toBeLessThan(40);
    expect(midWindow.paddingTop).toBe(offsets[midWindow.start]);
    expect(midWindow.paddingBottom).toBe(totalHeight - offsets[midWindow.end]);

    const bottomWindow = computeVirtualWindow({ ids, heights, scrollTop: totalHeight - 400, viewportHeight: 400 });
    expect(bottomWindow.end).toBe(500);
    expect(bottomWindow.paddingBottom).toBe(0);
    expect(bottomWindow.start).toBeGreaterThan(450);
  });

  it('finds offsets and computes scroll targets for off-screen rows including pinned offset', () => {
    const ids = Array.from({ length: 200 }, (_, i) => `row-${i}`);
    const heights = new Map<string, number>([['row-0', 100], ['row-1', 50]]);
    const offsets = buildOffsets(ids, heights, 70);
    expect(findIndexAtOffset(offsets, 0)).toBe(0);
    expect(findIndexAtOffset(offsets, 99)).toBe(0);
    expect(findIndexAtOffset(offsets, 100)).toBe(1);
    expect(findIndexAtOffset(offsets, 149)).toBe(1);
    expect(findIndexAtOffset(offsets, 150)).toBe(2);
    expect(findIndexAtOffset(offsets, offsets[200] + 500)).toBe(199);

    // Row 10 is below viewport [0..400]
    const targetDown = computeScrollTargetForIndex(offsets, 10, 0, 400, 0);
    expect(targetDown).toBe(offsets[11] - 400 + 4);
    // Row 10 is already visible when scrolled to targetDown
    expect(computeScrollTargetForIndex(offsets, 10, targetDown!, 400, 0)).toBeNull();
    // Row 0 is above viewport when scrolled to 500
    expect(computeScrollTargetForIndex(offsets, 0, 500, 400, 0)).toBe(0);
    // Pinned offset shifts item position down by 120px
    expect(computeScrollTargetForIndex(offsets, 0, 500, 400, 120)).toBe(116);
  });

  it('computes bounded average row height safely', () => {
    expect(averageRowHeight(new Map())).toBe(DEFAULT_ROW_HEIGHT);
    expect(averageRowHeight(new Map([['a', 0], ['b', -10], ['c', Number.NaN]]))).toBe(DEFAULT_ROW_HEIGHT);
    expect(averageRowHeight(new Map([['a', 10]]))).toBe(28);
    expect(averageRowHeight(new Map([['a', 500]]))).toBe(240);
    expect(averageRowHeight(new Map([['a', 60], ['b', 100]]))).toBe(80);
  });

  it('reuses precomputed offsets in computeVirtualWindow without rebuilding (C8)', () => {
    const ids = Array.from({ length: 100 }, (_, i) => `row-${i}`);
    const heights = new Map<string, number>([['row-0', 120], ['row-50', 90]]);
    const offsets = buildOffsets(ids, heights, 70);
    // Passing an empty heights map proves precomputed offsets were used directly.
    const win = computeVirtualWindow({
      ids,
      heights: new Map(),
      offsets,
      fallbackHeight: 70,
      scrollTop: offsets[50],
      viewportHeight: 350,
    });
    expect(win.virtualized).toBe(true);
    expect(win.visibleStart).toBe(50);
    expect(win.paddingTop).toBe(offsets[win.start]);
    expect(win.totalHeight).toBe(offsets[ids.length]);
  });

  it('does not re-run getComputedStyle when re-rendering a scrollOnly HistoryList with fresh children JSX (RC-01)', () => {
    const originalRO = globalThis.ResizeObserver;
    vi.stubGlobal('ResizeObserver', class {
      observe() {}
      unobserve() {}
      disconnect() {}
    });
    const getComputedStyleSpy = vi.spyOn(window, 'getComputedStyle');
    try {
      const listRef = createRef<HTMLDivElement>();
      const pinnedRef = createRef<HTMLDivElement>();
      const view = render(
        createElement(
          HistoryList,
          { scrollOnly: true, list: listRef, pinnedList: pinnedRef, pinned: [], onNearEnd: () => {} },
          createElement('div', { key: 'a' }, 'Initial content'),
        ),
      );
      const callsAfterMount = getComputedStyleSpy.mock.calls.length;
      expect(callsAfterMount).toBeGreaterThan(0);

      for (let i = 0; i < 5; i += 1) {
        view.rerender(
          createElement(
            HistoryList,
            { scrollOnly: true, list: listRef, pinnedList: pinnedRef, pinned: [], onNearEnd: () => {} },
            createElement('div', { key: `re-${i}` }, `Updated JSX ${i}`),
          ),
        );
      }
      expect(getComputedStyleSpy).toHaveBeenCalledTimes(callsAfterMount);
      view.unmount();
    } finally {
      getComputedStyleSpy.mockRestore();
      vi.stubGlobal('ResizeObserver', originalRO);
    }
  });

  it('coalesces ResizeObserver updates and defers height rebuilds while a row is animating (AP-01)', () => {
    vi.useFakeTimers();
    const originalRO = globalThis.ResizeObserver;
    const observers: Array<{ callback: ResizeObserverCallback }> = [];
    vi.stubGlobal('ResizeObserver', class {
      callback: ResizeObserverCallback;
      constructor(cb: ResizeObserverCallback) {
        this.callback = cb;
        observers.push(this);
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    });
    try {
      const listRef = createRef<HTMLDivElement>();
      const pinnedRef = createRef<HTMLDivElement>();
      const handleRef = createRef<HistoryListHandle>();
      const items = Array.from({ length: VIRTUALIZE_THRESHOLD + 20 }, (_, i) => ({ id: `row-${i}`, text: `Item ${i}` }));
      type RowItem = { id: string; text: string };
      const TypedHistoryList = HistoryList<RowItem>;
      const view = render(
        createElement(TypedHistoryList, {
          list: listRef,
          pinnedList: pinnedRef,
          handleRef,
          pinned: [],
          onNearEnd: () => {},
          virtualItems: {
            items,
            itemKey: (item: RowItem) => item.id,
            renderItem: (item: RowItem) =>
              createElement(
                'article',
                { key: item.id, 'data-record-id': item.id, className: 'history-row' },
                createElement('span', { className: 'clipboard-record-body', 'data-animating': item.id === 'row-0' ? 'true' : undefined }, item.text),
              ),
          },
        }),
      );
      const itemsBox = view.container.querySelector<HTMLElement>('.history-items')!;
      const row0 = view.container.querySelector<HTMLElement>('[data-record-id="row-0"]')!;
      let currentHeight = 40;
      Object.defineProperty(row0, 'offsetHeight', { configurable: true, get: () => currentHeight });

      const initialPaddingBottom = itemsBox.style.paddingBottom;
      const fireAllObservers = () => {
        for (const entry of observers) entry.callback([], {} as ResizeObserver);
      };

      // Simulate 10 mid-animation frames resizing row-0 while data-animating="true" is active.
      for (let frame = 1; frame <= 10; frame += 1) {
        currentHeight = 40 + frame * 8;
        act(() => {
          fireAllObservers();
          vi.advanceTimersByTime(16);
        });
        expect(itemsBox.style.paddingBottom).toBe(initialPaddingBottom);
      }

      // Once animation settles and data-animating is cleared, the deferred rebuild applies ONLY row-0 (122px)
      // while leaving all unmeasured rows strictly at DEFAULT_ROW_HEIGHT (34px) so paddingBottom never explodes.
      row0.querySelector('.clipboard-record-body')!.removeAttribute('data-animating');
      act(() => {
        vi.advanceTimersByTime(50);
      });
      expect(itemsBox.style.paddingBottom).not.toBe(initialPaddingBottom);
      const settledPadding = parseFloat(itemsBox.style.paddingBottom);
      expect(settledPadding % DEFAULT_ROW_HEIGHT).toBe(0);
      let metrics = handleRef.current!.getVirtualMetrics();
      expect(metrics.heights.get('row-0')).toBe(122);
      expect(metrics.offsets![2] - metrics.offsets![1]).toBe(DEFAULT_ROW_HEIGHT);

      // Without data-animating, multiple synchronous ResizeObserver callbacks coalesce into the next frame.
      currentHeight = 160;
      act(() => {
        fireAllObservers();
        fireAllObservers();
        fireAllObservers();
      });
      expect(handleRef.current!.getVirtualMetrics().heights.get('row-0')).toBe(122);
      act(() => {
        vi.advanceTimersByTime(20);
      });
      metrics = handleRef.current!.getVirtualMetrics();
      expect(metrics.heights.get('row-0')).toBe(162);
      expect(metrics.offsets![2] - metrics.offsets![1]).toBe(DEFAULT_ROW_HEIGHT);
      view.unmount();
    } finally {
      vi.stubGlobal('ResizeObserver', originalRO);
      vi.useRealTimers();
    }
  });

  it('uses deterministic per-item height estimates without global average drift and keeps global scrollbar progress invariant across paging', () => {
    const ids = Array.from({ length: 100 }, (_, i) => `row-${i}`);
    const estimates = ids.map((_, i) => (i % 4 === 0 ? 76 : 34));
    const heights = new Map<string, number>([['row-0', 120]]);
    const offsets = buildOffsets(ids, heights, DEFAULT_ROW_HEIGHT, estimates);
    expect(offsets[1]).toBe(120);
    expect(offsets[2] - offsets[1]).toBe(34);
    expect(offsets[5] - offsets[4]).toBe(76);

    // Continuous fractional index round-trip.
    const frac = offsetToFractionalIndex(offsets, 120 + 17);
    expect(frac).toBeCloseTo(1.5, 4);
    expect(fractionalIndexToOffset(offsets, frac)).toBeCloseTo(120 + 17, 4);

    // Appending page 2 and evicting head page 1 keeps thumb position steady instead of bouncing to 100% and jumping up.
    const page1Ids = Array.from({ length: 50 }, (_, i) => `r-${i}`);
    const page1Offsets = buildOffsets(page1Ids, new Map(), 34);
    const page1Content = page1Offsets[50]; // 1700
    const viewport = 400;
    const atPage1Bottom = computeGlobalScrollbarMetrics({
      top: page1Content - viewport,
      height: viewport,
      content: page1Content,
      track: viewport,
      pinnedOffset: 0,
      overflow: false,
      offsets: page1Offsets,
      virtualRange: { totalCount: 1000, windowStartIndex: 0, hasMore: true, hasNewer: false },
    });
    expect(atPage1Bottom.useGlobal).toBe(true);
    // Nowhere near 100% (track - thumbSize) when 950 rows still remain below.
    expect(atPage1Bottom.translateY).toBeLessThan(30);

    const page2Ids = Array.from({ length: 100 }, (_, i) => `r-${i}`);
    const page2Offsets = buildOffsets(page2Ids, new Map(), 34);
    const afterPage2Append = computeGlobalScrollbarMetrics({
      top: page1Content - viewport,
      height: viewport,
      content: page2Offsets[100],
      track: viewport,
      pinnedOffset: 0,
      overflow: false,
      offsets: page2Offsets,
      virtualRange: { totalCount: 1000, windowStartIndex: 0, hasMore: true, hasNewer: false },
    });
    expect(afterPage2Append.translateY).toBeCloseTo(atPage1Bottom.translateY, 1);

    // Sliding window eviction of 50 head rows preserves exact thumb position.
    const preEvictIds = Array.from({ length: 250 }, (_, i) => `r-${i}`);
    const preEvictOffsets = buildOffsets(preEvictIds, new Map(), 34);
    const preEvict = computeGlobalScrollbarMetrics({
      top: 120 * 34,
      height: viewport,
      content: preEvictOffsets[250],
      track: viewport,
      pinnedOffset: 0,
      overflow: false,
      offsets: preEvictOffsets,
      virtualRange: { totalCount: 1000, windowStartIndex: 0, hasMore: true, hasNewer: false },
    });
    const postEvictIds = Array.from({ length: 250 }, (_, i) => `r-${i + 50}`);
    const postEvictOffsets = buildOffsets(postEvictIds, new Map(), 34);
    const postEvict = computeGlobalScrollbarMetrics({
      top: 70 * 34,
      height: viewport,
      content: postEvictOffsets[250],
      track: viewport,
      pinnedOffset: 0,
      overflow: false,
      offsets: postEvictOffsets,
      virtualRange: { totalCount: 1000, windowStartIndex: 50, hasMore: true, hasNewer: true },
    });
    expect(postEvict.translateY).toBeCloseTo(preEvict.translateY, 1);

    // Reaches bottom only when !hasMore.
    const atTail = computeGlobalScrollbarMetrics({
      top: page1Content - viewport,
      height: viewport,
      content: page1Content,
      track: viewport,
      pinnedOffset: 0,
      overflow: false,
      offsets: page1Offsets,
      virtualRange: { totalCount: 1000, windowStartIndex: 950, hasMore: false, hasNewer: true },
    });
    expect(atTail.translateY).toBeCloseTo(viewport - atTail.thumbSize, 1);
  });
});
