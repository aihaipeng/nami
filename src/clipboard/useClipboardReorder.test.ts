import { describe, expect, it } from 'vitest';
import { applyLocalReorder, type ClipboardRecord } from './useClipboard';
import {
  computeEdgeScrollSpeed,
  computeReorderAnchors,
  computeTargetIndex,
} from './useClipboardReorder';

const rec = (id: string, isPinned: boolean, isFavorite: boolean): ClipboardRecord => ({
  id,
  kind: 'text',
  text: id,
  date: '2026-12-01T00:00:00Z',
  isPinned,
  isFavorite,
});

describe('useClipboardReorder pure geometry & optimistic reorder', () => {
  it('computes monotonic target indices across uniform and variable row heights', () => {
    const tops = [0, 74, 148, 222];
    const heights = [70, 70, 70, 70];
    expect(computeTargetIndex(tops, heights, 0, 20)).toBe(0);
    expect(computeTargetIndex(tops, heights, 0, 80)).toBe(1);
    expect(computeTargetIndex(tops, heights, 0, 160)).toBe(2);
    expect(computeTargetIndex(tops, heights, 0, 300)).toBe(3);

    expect(computeTargetIndex(tops, heights, 3, -80)).toBe(2);
    expect(computeTargetIndex(tops, heights, 3, -240)).toBe(0);
  });

  it('computes beforeId/afterId anchors accurately for top, middle, and bottom drops', () => {
    const ids = ['a', 'b', 'c', 'd'];
    expect(computeReorderAnchors(ids, 2, 0)).toEqual({ beforeId: null, afterId: 'a' });
    expect(computeReorderAnchors(ids, 0, 3)).toEqual({ beforeId: 'd', afterId: null });
    expect(computeReorderAnchors(ids, 0, 2)).toEqual({ beforeId: 'c', afterId: 'd' });
    expect(computeReorderAnchors(ids, 3, 1)).toEqual({ beforeId: 'a', afterId: 'b' });
    expect(computeReorderAnchors(ids, 1, 1)).toBeNull();
  });

  it('ramps edge auto-scroll speed quadratically near top and bottom boundaries', () => {
    expect(computeEdgeScrollSpeed(200, 100, 400)).toBe(0);
    expect(computeEdgeScrollSpeed(110, 100, 400)).toBeLessThan(0);
    expect(computeEdgeScrollSpeed(100, 100, 400)).toBe(-14);
    expect(computeEdgeScrollSpeed(390, 100, 400)).toBeGreaterThan(0);
    expect(computeEdgeScrollSpeed(400, 100, 400)).toBe(14);
  });

  it('applyLocalReorder moves within matching group and detects invalid scopes or missing anchors', () => {
    const items = [
      rec('p1', true, true),
      rec('p2', true, false),
      rec('f1', false, true),
      rec('f2', false, true),
    ];

    const pinnedMoved = applyLocalReorder(items, 'pinned', 'p2', null, 'p1');
    expect(pinnedMoved.applied).toBe(true);
    expect(pinnedMoved.records.map((r) => r.id)).toEqual(['p2', 'p1', 'f1', 'f2']);

    const favMoved = applyLocalReorder(items, 'favorites', 'f1', 'f2', null);
    expect(favMoved.applied).toBe(true);
    expect(favMoved.touchedTail).toBe(true);
    expect(favMoved.records.map((r) => r.id)).toEqual(['p1', 'p2', 'f2', 'f1']);

    // Cross-group move is rejected safely.
    expect(applyLocalReorder(items, 'pinned', 'f1', null, 'p1').applied).toBe(false);
    expect(applyLocalReorder(items, 'favorites', 'p1', null, 'f1').applied).toBe(false);
    // Missing anchors report applied: false so caller can invalidate mismatched caches.
    expect(applyLocalReorder(items, 'pinned', 'p1', 'missing', null).applied).toBe(false);
  });
});
