// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount } from './harness';
import type { ClipboardKind, ClipboardPage, ClipboardRecord } from '../../src/clipboard/useClipboard';
import { matchesKindFilter } from '../../src/clipboard/useClipboard';
import type { HistoryFilterId } from '../../src/shared/RecordToolbar';

let records: ClipboardRecord[];

function queryPage(query = '', favoritesOnly = false, kind?: ClipboardKind, bookmarkId?: string): ClipboardPage {
  const pinned = records.filter((r) => r.isPinned);
  const unpinned = records.filter((r) => !r.isPinned);
  const ordered = favoritesOnly || bookmarkId
    ? [...pinned, ...unpinned]
    : [...pinned, ...[...unpinned].sort((a, b) => Date.parse(b.date) - Date.parse(a.date))];
  const matches = ordered.filter(
    (record) => (!favoritesOnly || record.isFavorite)
      && (!bookmarkId || record.bookmarkId === bookmarkId)
      && matchesKindFilter(record, kind)
      && record.text.toLowerCase().includes(query.toLowerCase()),
  );
  return { records: structuredClone(matches), cursor: null, hasMore: false, totalRecords: matches.length };
}

const row = (id: string) => document.querySelector<HTMLElement>(`[data-record-id="${id}"]`)!;
const rowButton = (id: string) => row(id).querySelector<HTMLButtonElement>('.history-row-select')!;
const visibleIds = () => [...document.querySelectorAll<HTMLElement>('.clipboard-panel .history-row:not([hidden])')]
  .map((el) => el.dataset.recordId!);

function selectFooterFilter(id: HistoryFilterId) {
  fireEvent.click(document.querySelector<HTMLButtonElement>('.clipboard-panel .history-filter-trigger')!);
  fireEvent.click(document.querySelector<HTMLButtonElement>(`.history-filter-popover [data-filter-option="${id}"]`)!);
}

function mockVerticalGeometry(rowOrder: string[], rowHeight: number | number[] = 68, gap = 4) {
  const viewport = document.querySelector<HTMLElement>('.history-viewport')!;
  vi.spyOn(viewport, 'getBoundingClientRect').mockReturnValue({
    left: 20, right: 360, top: 60, bottom: 520, width: 340, height: 460, x: 20, y: 60, toJSON: () => ({}),
  });
  let top = 0;
  rowOrder.forEach((id, idx) => {
    const el = row(id);
    const height = Array.isArray(rowHeight) ? (rowHeight[idx] ?? 68) : rowHeight;
    if (el) {
      Object.defineProperties(el, {
        offsetTop: { value: top, configurable: true },
        offsetHeight: { value: height, configurable: true },
      });
    }
    top += height + gap;
  });
}

describe('clipboard drag-to-reorder UI & smart handoff', () => {
  beforeEach(() => {
    bridge.snapshot.bookmarkGroups = [
      { id: 'bm-1', name: 'Tag 1', color: 'amber', position: 0, createdAt: 1 },
    ];
    records = [
      { id: 'p1', kind: 'text', text: 'Pin One', date: '2026-11-15T04:00:00Z', isPinned: true, isFavorite: true, bookmarkId: 'bm-1' },
      { id: 'p2', kind: 'text', text: 'Pin Two', date: '2026-11-15T03:00:00Z', isPinned: true, isFavorite: false, bookmarkId: null },
      { id: 'p3', kind: 'text', text: 'Pin Three', date: '2026-11-15T02:00:00Z', isPinned: true, isFavorite: true, bookmarkId: 'bm-1' },
      { id: 'f1', kind: 'text', text: 'Fav One', date: '2026-11-15T06:00:00Z', isPinned: false, isFavorite: true, bookmarkId: 'bm-1' },
      { id: 'f2', kind: 'text', text: 'Fav Two', date: '2026-11-15T05:00:00Z', isPinned: false, isFavorite: true, bookmarkId: 'bm-1' },
      { id: 'u1', kind: 'text', text: 'Plain One', date: '2026-11-15T07:00:00Z', isPinned: false, isFavorite: false, bookmarkId: null },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    let rev = 0;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_query') {
        const req = args as { query: string; favoritesOnly: boolean; kind?: ClipboardKind; bookmarkId?: string };
        const encode = (p: ClipboardPage) => ({
          ...p,
          records: p.records.map((r) => ({ ...r, sourceAppId: null })),
          sources: {},
        });
        return { page: encode(queryPage(req.query, req.favoritesOnly, req.kind, req.bookmarkId)), alternate: null };
      }
      if (name === 'clipboard_record_reorder') {
        const { scope, recordId, beforeId, afterId } = args as {
          scope: 'pinned' | 'favorites'; recordId: string; beforeId: string | null; afterId: string | null;
        };
        const moving = records.find((r) => r.id === recordId)!;
        const next = records.filter((r) => r.id !== recordId);
        let idx = beforeId ? next.findIndex((r) => r.id === beforeId) + 1 : next.findIndex((r) => r.id === afterId);
        if (idx < 0) idx = scope === 'pinned' ? 0 : next.length;
        next.splice(idx, 0, moving);
        records = next;
        bridge.listeners.get('clipboard_changed')?.forEach((cb) => cb({ payload: { revision: ++rev, immediate: true } }));
        return;
      }
      if (name === 'clipboard_record_use') {
        return { status: 'dispatched', copyStatus: 'current', code: null };
      }
      return original(name, args);
    });
  });

  it('reorders pinned records via pointer drag, suppresses trailing click, and keeps unpinned items on external drag', async () => {
    await mount('clipboard');
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p2', 'p3', 'u1', 'f1', 'f2']));

    // Pinned rows with >= 2 items are reorderable (draggable="false"); unpinned All rows stay draggable="true".
    expect(rowButton('p1').getAttribute('draggable')).toBe('false');
    expect(rowButton('u1').getAttribute('draggable')).toBe('true');

    mockVerticalGeometry(['p1', 'p2', 'p3']);

    await act(async () => {
      fireEvent.pointerDown(rowButton('p1'), { button: 0, isPrimary: true, pointerId: 1, clientX: 120, clientY: 30 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 1, clientX: 120, clientY: 200 }));
      window.dispatchEvent(new PointerEvent('pointerup', { pointerId: 1, clientX: 120, clientY: 200 }));
    });

    // Trailing click synthesized after drag drop must NOT activate/paste the record.
    fireEvent.click(rowButton('p1'));
    expect(calls('clipboard_record_use')).toHaveLength(0);

    await waitFor(() => {
      expect(calls('clipboard_record_reorder').at(-1)?.[1]).toEqual({
        scope: 'pinned',
        recordId: 'p1',
        beforeId: 'p3',
        afterId: null,
      });
    });
    expect(visibleIds().slice(0, 3)).toEqual(['p2', 'p3', 'p1']);
  });

  it('reorders unpinned favorites in Favorites view without affecting All view, and rolls back on failure', async () => {
    await mount('clipboard');
    await waitFor(() => expect(visibleIds()).toHaveLength(6));
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p3', 'f1', 'f2']));

    expect(rowButton('f1').getAttribute('draggable')).toBe('false');
    mockVerticalGeometry(['f1', 'f2']);

    await act(async () => {
      fireEvent.pointerDown(rowButton('f2'), { button: 0, isPrimary: true, pointerId: 2, clientX: 120, clientY: 100 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 2, clientX: 120, clientY: 20 }));
      window.dispatchEvent(new PointerEvent('pointerup', { pointerId: 2, clientX: 120, clientY: 20 }));
    });

    await waitFor(() => {
      expect(calls('clipboard_record_reorder').at(-1)?.[1]).toEqual({
        scope: 'favorites',
        recordId: 'f2',
        beforeId: null,
        afterId: 'f1',
        bookmarkId: 'bm-1',
      });
    });
    expect(visibleIds()).toEqual(['p1', 'p3', 'f2', 'f1']);

    // All view remains sorted by copy date (`f1` before `f2`).
    selectFooterFilter('all');
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p2', 'p3', 'u1', 'f1', 'f2']));

    // Reordering in Favorites rolls back gracefully if backend fails.
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p3', 'f2', 'f1']));
    const baseImpl = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_reorder') throw new Error('storage_busy');
      return baseImpl(name, args);
    });
    mockVerticalGeometry(['f2', 'f1']);
    await act(async () => {
      fireEvent.pointerDown(rowButton('f1'), { button: 0, isPrimary: true, pointerId: 3, clientX: 120, clientY: 100 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 3, clientX: 120, clientY: 20 }));
      window.dispatchEvent(new PointerEvent('pointerup', { pointerId: 3, clientX: 120, clientY: 20 }));
    });
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p3', 'f2', 'f1']));
  });

  it('hands off seamlessly to native external drag when pointer leaves list horizontal bounds and respects Escape/search/single-item guards', async () => {
    await mount('clipboard');
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p2', 'p3', 'u1', 'f1', 'f2']));
    mockVerticalGeometry(['p1', 'p2', 'p3']);

    // 1. Escape cancels active reorder without calling clipboard_record_reorder.
    await act(async () => {
      fireEvent.pointerDown(rowButton('p1'), { button: 0, isPrimary: true, pointerId: 4, clientX: 120, clientY: 30 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 4, clientX: 120, clientY: 120 }));
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    });
    expect(calls('clipboard_record_reorder')).toHaveLength(0);
    expect(row( 'p1' ).hasAttribute('data-dragging')).toBe(false);

    // 2. Smart handoff: dragging pointer outside list horizontal bounds (left < 16) invokes clipboard_record_drag.
    await act(async () => {
      fireEvent.pointerDown(rowButton('p2'), { button: 0, isPrimary: true, pointerId: 5, clientX: 120, clientY: 100 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 5, clientX: 120, clientY: 140 }));
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 5, clientX: 10, clientY: 140 }));
    });
    await waitFor(() => {
      expect(calls('clipboard_record_drag').at(-1)?.[1]).toEqual({ recordId: 'p2' });
    });
    expect(calls('clipboard_record_reorder')).toHaveLength(0);

    // 3. Search query disables reorder so even multiple pinned items keep draggable="true" directly.
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search clipboard' }), { target: { value: 'Pin' } });
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p2', 'p3']));
    expect(rowButton('p1').getAttribute('draggable')).toBe('true');

    // 4. Single pinned item is not reorderable (draggable="true").
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search clipboard' }), { target: { value: '' } });
    await waitFor(() => expect(visibleIds()).toHaveLength(6));
    records = records.filter((r) => !r.isPinned || r.id === 'p1');
    await emit('clipboard_changed', { revision: 99, immediate: true });
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'u1', 'f1', 'f2']));
    expect(rowButton('p1').getAttribute('draggable')).toBe('true');
  });

  it('keeps pinned and Favorites order stable when a record is activated/copied', async () => {
    await mount('clipboard');
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p2', 'p3', 'u1', 'f1', 'f2']));

    await act(async () => {
      fireEvent.click(rowButton('p3'));
    });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'p3', action: 'activate' }));
    expect(visibleIds().slice(0, 3)).toEqual(['p1', 'p2', 'p3']);

    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(visibleIds()).toEqual(['p1', 'p3', 'f1', 'f2']));
    await act(async () => {
      fireEvent.click(rowButton('f2'));
    });
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(2));
    expect(visibleIds()).toEqual(['p1', 'p3', 'f1', 'f2']);
  });

  it('reorders tall screenshot rows past short text rows in both pinned and bookmark groups', async () => {
    records = [
      { id: 'p-img', kind: 'image', text: '', date: '2026-11-15T04:00:00Z', isPinned: true, isFavorite: true, bookmarkId: 'bm-1' },
      { id: 'p-txt', kind: 'text', text: 'Short Pin', date: '2026-11-15T03:00:00Z', isPinned: true, isFavorite: false, bookmarkId: null },
      { id: 'f-img', kind: 'image', text: '', date: '2026-11-15T06:00:00Z', isPinned: false, isFavorite: true, bookmarkId: 'bm-1' },
      { id: 'f-txt', kind: 'text', text: 'Short Fav', date: '2026-11-15T05:00:00Z', isPinned: false, isFavorite: true, bookmarkId: 'bm-1' },
    ];
    await mount('clipboard');
    await waitFor(() => expect(visibleIds()).toEqual(['p-img', 'p-txt', 'f-img', 'f-txt']));

    // Drag tall pinned screenshot (200px) down past short text row (38px).
    mockVerticalGeometry(['p-img', 'p-txt'], [200, 38]);
    await act(async () => {
      fireEvent.pointerDown(rowButton('p-img'), { button: 0, isPrimary: true, pointerId: 10, clientX: 120, clientY: 160 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 10, clientX: 120, clientY: 205 }));
      window.dispatchEvent(new PointerEvent('pointerup', { pointerId: 10, clientX: 120, clientY: 205 }));
    });
    await waitFor(() => {
      expect(calls('clipboard_record_reorder').at(-1)?.[1]).toEqual({
        scope: 'pinned',
        recordId: 'p-img',
        beforeId: 'p-txt',
        afterId: null,
      });
    });
    expect(visibleIds().slice(0, 2)).toEqual(['p-txt', 'p-img']);

    // Drag tall pinned screenshot (200px) back up past short text row (38px).
    mockVerticalGeometry(['p-txt', 'p-img'], [38, 200]);
    await act(async () => {
      fireEvent.pointerDown(rowButton('p-img'), { button: 0, isPrimary: true, pointerId: 11, clientX: 120, clientY: 200 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 11, clientX: 120, clientY: 155 }));
      window.dispatchEvent(new PointerEvent('pointerup', { pointerId: 11, clientX: 120, clientY: 155 }));
    });
    await waitFor(() => {
      expect(calls('clipboard_record_reorder').at(-1)?.[1]).toEqual({
        scope: 'pinned',
        recordId: 'p-img',
        beforeId: null,
        afterId: 'p-txt',
      });
    });
    expect(visibleIds().slice(0, 2)).toEqual(['p-img', 'p-txt']);

    // Switch to bookmark group and drag tall screenshot (200px) down past short text row (38px).
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(visibleIds()).toEqual(['p-img', 'f-img', 'f-txt']));
    mockVerticalGeometry(['f-img', 'f-txt'], [200, 38]);
    await act(async () => {
      fireEvent.pointerDown(rowButton('f-img'), { button: 0, isPrimary: true, pointerId: 12, clientX: 120, clientY: 240 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 12, clientX: 120, clientY: 285 }));
      window.dispatchEvent(new PointerEvent('pointerup', { pointerId: 12, clientX: 120, clientY: 285 }));
    });
    await waitFor(() => {
      expect(calls('clipboard_record_reorder').at(-1)?.[1]).toEqual({
        scope: 'favorites',
        recordId: 'f-img',
        beforeId: 'f-txt',
        afterId: null,
        bookmarkId: 'bm-1',
      });
    });
    expect(visibleIds()).toEqual(['p-img', 'f-txt', 'f-img']);
  });

  it('extends an active favorites drag session when additional pages append during edge-scroll', async () => {
    const initial = Array.from({ length: 4 }, (_, i) => ({
      id: `f-${i}`,
      date: `2026-12-02T12:0${4 - i}:00Z`,
      kind: 'text' as const,
      text: `Fav ${i}`,
      isFavorite: true,
      bookmarkId: 'bm-1',
      isPinned: false,
    }));
    const extra = Array.from({ length: 2 }, (_, i) => ({
      id: `f-${i + 4}`,
      date: `2026-12-02T11:5${9 - i}:00Z`,
      kind: 'text' as const,
      text: `Fav ${i + 4}`,
      isFavorite: true,
      bookmarkId: 'bm-1',
      isPinned: false,
    }));
    records = [...initial, ...extra];
    let allowSecondPage = false;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_query') {
        const req = (args ?? {}) as { cursor?: unknown };
        const encode = (list: ClipboardRecord[], cursor: { older: string } | null, hasMore: boolean) => ({
          page: {
            records: structuredClone(list).map((r) => ({ ...r, sourceAppId: null })),
            cursor,
            hasMore,
            totalRecords: records.length,
            bands: null,
            sources: {},
          },
          alternate: null,
        });
        if (!req.cursor) {
          return encode(initial, { older: 'cursor-1' }, true);
        }
        return allowSecondPage ? encode(extra, null, false) : encode([], { older: 'cursor-1' }, true);
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(visibleIds()).toEqual(['f-0', 'f-1', 'f-2', 'f-3']));
    selectFooterFilter('bookmark:bm-1');
    // Wait for the bookmark-scoped query to settle (`displayReady` -> reorderable `draggable="false"`),
    // because `visibleIds()` already matches `f-0..f-3` from the initial All view while the filter switch is in flight.
    await waitFor(() => {
      expect(visibleIds()).toEqual(['f-0', 'f-1', 'f-2', 'f-3']);
      expect(rowButton('f-0').getAttribute('draggable')).toBe('false');
    });

    const scroller = document.querySelector<HTMLDivElement>('.clipboard-panel .history-list')!;
    Object.defineProperties(scroller, {
      clientHeight: { configurable: true, value: 180 },
      scrollHeight: { configurable: true, value: 420 },
      getBoundingClientRect: { configurable: true, value: () => ({ left: 0, top: 0, right: 320, bottom: 180, width: 320, height: 180 }) },
    });
    const geom = (ids: string[]) => mockVerticalGeometry(ids, 52, 8);
    geom(['f-0', 'f-1', 'f-2', 'f-3']);

    // Start dragging f-0 near bottom edge, then load page 2 mid-drag and drop at the newly appended tail.
    await act(async () => {
      fireEvent.pointerDown(rowButton('f-0'), { button: 0, isPrimary: true, pointerId: 21, clientX: 120, clientY: 80 });
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 21, clientX: 120, clientY: 165 }));
    });
    allowSecondPage = true;
    await act(async () => {
      scroller.scrollTop = 220;
      fireEvent.scroll(scroller);
    });
    await waitFor(() => expect(visibleIds()).toEqual(['f-0', 'f-1', 'f-2', 'f-3', 'f-4', 'f-5']));
    geom(['f-0', 'f-1', 'f-2', 'f-3', 'f-4', 'f-5']);

    await act(async () => {
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 21, clientX: 120, clientY: 165 }));
      window.dispatchEvent(new PointerEvent('pointerup', { pointerId: 21, clientX: 120, clientY: 165 }));
    });
    await waitFor(() => expect(calls('clipboard_record_reorder')).toHaveLength(1));
    expect(calls('clipboard_record_reorder').at(-1)?.[1]).toEqual({
      scope: 'favorites',
      recordId: 'f-0',
      beforeId: 'f-5',
      afterId: null,
      bookmarkId: 'bm-1',
    });
  });
});
