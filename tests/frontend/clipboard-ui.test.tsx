// @vitest-environment jsdom
// @ts-expect-error Vitest runs in Node; the app's TypeScript configuration includes browser types only.
import { readFileSync } from 'node:fs';
import { act, fireEvent, render, renderHook, screen, waitFor, within } from '@testing-library/react';
import { StrictMode } from 'react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount, windowState } from './harness';
import { FilesPreviewIconSlot, ImagePreview } from '../../src/clipboard/ClipboardMedia';
import { deleteRepeatStepIntervalMs } from '../../src/clipboard/Clipboard';
import { ClipboardNotePreview } from '../../src/clipboard/ClipboardNotePreview';
import { ClipboardTextPreview } from '../../src/clipboard/ClipboardTextPreview';
import { countUnicodeScalars, formatListTitle } from '../../src/clipboard/previewText';
import { classifyRecordTextSubtype, INACTIVE_BUCKET_MAX_RECORDS, matchesKindFilter, pruneInactiveFilterBuckets, useClipboard } from '../../src/clipboard/useClipboard';
import { translator } from '../../src/shared/i18n';
import { applyFaviconUpdate, resetFaviconSessionCache } from '../../src/clipboard/linkPreview';
import { HistoryFooter } from '../../src/shared/HistoryFooter';
import { isEditableOutsideTarget } from '../../src/shared/FloatingPanel';
import { suppressHover } from '../../src/shared/windowMoveGuard';
import { DEFAULT_SMART_VIEWS } from '../../src/shared/smartViews';
import { RecordToolbar, type HistoryFilterId } from '../../src/shared/RecordToolbar';
import { RecordHeading } from '../../src/shared/RecordHeading';
import { useRecordBrowser } from '../../src/shared/useRecordBrowser';
import type { ClipboardKind, ClipboardPage, ClipboardRecord } from '../../src/clipboard/useClipboard';

let records: ClipboardRecord[];
let queryHandler: ((args: { direction?: 'older' | 'newer'; query: string; favoritesOnly: boolean; bookmarkId?: string; kind?: ClipboardKind; cursor: unknown; ordinaryOffset?: number }) => Promise<ClipboardPage>) | undefined;
const cursor = { pinned: false, createdAt: 1794650400000, sequence: 100 };
function page(query = '', favoritesOnly = false, kind?: ClipboardKind, bookmarkId?: string): ClipboardPage {
  const onlyBookmarked = Boolean(favoritesOnly || bookmarkId);
  const matches = records.filter((record) => (!bookmarkId || record.bookmarkId === bookmarkId || record.isFavorite) && (!onlyBookmarked || record.isFavorite || Boolean(record.bookmarkId)) && matchesKindFilter(record, kind) && record.text.toLowerCase().includes(query.toLowerCase()));
  return { records: structuredClone(matches), cursor: null, hasMore: false, totalRecords: matches.length };
}
const row = (id: string) => document.querySelector<HTMLElement>(`[data-record-id="${id}"]`)!;
const clickRowMenu = (id: string, name: string) => {
  fireEvent.contextMenu(row(id));
  fireEvent.click(screen.getByRole('menuitem', { name }));
};
const filterTrigger = () => document.querySelector<HTMLButtonElement>('.clipboard-panel .history-filter-trigger')!;
const selectFooterFilter = (id: HistoryFilterId) => {
  fireEvent.click(filterTrigger());
  const option = document.querySelector<HTMLButtonElement>(`.history-filter-popover [data-filter-option="${id}"]`)!;
  fireEvent.click(option);
};
function scrollNearEnd() {
  const element = document.querySelector<HTMLElement>('.history-list')!;
  Object.defineProperties(element, { clientHeight: { value: 100, configurable: true }, scrollHeight: { value: 500, configurable: true } });
  element.scrollTop = 400;
  fireEvent.wheel(element);
  fireEvent.scroll(element);
}
const listRows = () => document.querySelectorAll('.clipboard-panel .history-row:not([hidden])');

beforeEach(() => {
  bridge.snapshot.bookmarkGroups = [
    { id: 'bm-1', name: 'Tag 1', color: 'amber', position: 0, createdAt: 1 },
  ];
  records = [
    { id: 'first', kind: 'text', text: 'Saved text', date: '2026-11-14T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    { id: 'pinned', kind: 'files', text: '/tmp/synthetic.txt', date: '2026-11-14T11:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: true },
  ];
  queryHandler = undefined;
  const original = bridge.invoke.getMockImplementation()!;
  let revision = 0;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_query') {
      const request = args as { query: string; favoritesOnly: boolean; bookmarkId?: string; kind?: ClipboardKind; cursor: unknown };
      const encode = (page: ClipboardPage) => {
        const sources: Record<string, NonNullable<ClipboardRecord['sourceApp']>> = {};
        const records = page.records.map(({ sourceApp, ...record }) => {
          const id = sourceApp ? Object.keys(sources).find((key) => JSON.stringify(sources[key]) === JSON.stringify(sourceApp)) ?? String(Object.keys(sources).length + 1) : null;
          if (id) sources[id] = sourceApp!;
          return { ...record, sourceAppId: id ? Number(id) : null };
        });
        return { ...page, records, sources };
      };
      const result = queryHandler ? await queryHandler(request) : page(request.query, request.favoritesOnly, request.kind, request.bookmarkId);
      return { page: encode(result), alternate: request.cursor ? null : encode(page(request.query, !(request.favoritesOnly || request.bookmarkId), request.kind)) };
    }
    if (name === 'clipboard_files') return [{ path: '/tmp/synthetic.txt', name: 'synthetic.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }];
    if (name === 'clipboard_record_detail') {
      const record = records.find(({ id }) => id === (args as { recordId: string }).recordId)!;
      return { title: record.title ?? '', text: record.text, kind: record.kind };
    }
    if (name === 'clipboard_record_update') {
      const { recordId, action, title, text, bookmarkId: nextBookmarkId, bookmarkIds: nextBookmarkIds } = args as { recordId: string; action: string; title?: string; text?: string; bookmarkId?: string | null; bookmarkIds?: string[] };
      const record = records.find(({ id }) => id === recordId)!;
      if (action === 'edit') {
        record.title = title;
        if (text !== undefined) {
          record.text = text;
          record.textSubtype = record.kind === 'text' ? classifyRecordTextSubtype(text) : undefined;
        }
      }
      if (action === 'delete') records = records.filter(({ id }) => id !== recordId);
      if (action === 'favorite') {
        record.isFavorite = !record.isFavorite;
        record.bookmarkId = record.isFavorite ? (bridge.snapshot.bookmarkGroups[0]?.id ?? null) : null;
        (record as { bookmarkIds?: string[] }).bookmarkIds = record.bookmarkId ? [record.bookmarkId] : [];
      }
      if (action === 'bookmark') {
        const nextIds = nextBookmarkIds ?? (nextBookmarkId ? [nextBookmarkId] : []);
        (record as { bookmarkIds?: string[] }).bookmarkIds = [...nextIds];
        record.bookmarkId = nextIds.at(-1) ?? null;
        record.isFavorite = nextIds.length > 0;
      }
      if (action === 'pin') record.isPinned = !record.isPinned;
      const changePayload = action === 'delete'
        ? { revision: ++revision, immediate: true, recordId, recordIds: [recordId], deleted: true }
        : { revision: ++revision, immediate: true };
      bridge.listeners.get('clipboard_changed')?.forEach((callback) => callback({ payload: changePayload }));
      return;
    }
    if (name === 'clipboard_records_delete_batch') {
      const { recordIds } = args as { recordIds: string[] };
      const idSet = new Set(recordIds);
      const deletedIds = records.filter(({ id }) => idSet.has(id)).map(({ id }) => id);
      records = records.filter(({ id }) => !idSet.has(id));
      if (deletedIds.length > 0) {
        const changePayload = deletedIds.length === 1
          ? { revision: ++revision, immediate: true, recordId: deletedIds[0], recordIds: deletedIds, deleted: true }
          : { revision: ++revision, immediate: true, recordIds: deletedIds, deleted: true };
        bridge.listeners.get('clipboard_changed')?.forEach((callback) => callback({ payload: changePayload }));
      }
      return { deletedIds };
    }
    if (name === 'clipboard_record_use') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_record_copy') return { status: 'dispatched', copyStatus: 'current', code: null };
    return original(name, args);
  });
});

describe('clipboard type filters', () => {
  it('pastes the record on activation without showing a loading beam', async () => {
    await mount('clipboard'); await waitFor(() => expect(row('first')).toBeTruthy());
    const original = bridge.invoke.getMockImplementation()!;
    let finish!: (value: unknown) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'clipboard_record_use' ? new Promise((resolve) => { finish = resolve; }) : original(name, args));
    fireEvent.click(row('first').querySelector('.history-row-select')!);
    expect(screen.queryByRole('progressbar')).toBeNull();
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });
    await act(async () => finish({ status: 'dispatched', copyStatus: 'current', code: null }));
    expect(screen.queryByRole('progressbar')).toBeNull();
  });

  it('keeps the original rows and current category when an external capture creates a record', async () => {
    const original = { ...records[0], isFavorite: true, bookmarkId: 'bm-1' };
    const newer = { ...original, id: 'newer', date: '2026-11-15T12:00:00Z' };
    records = [records[1], newer, original];
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    selectFooterFilter('bookmark:bm-1');
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await waitFor(() => expect(ids()).toEqual(['pinned', 'newer', 'first']));
    const originalRow = row('first');
    const list = originalRow.closest('.history-list')!;
    list.scrollTop = 20;
    expect(ids()).toEqual(['pinned', 'newer', 'first']);
    records = [records[0], { ...original, id: 'copy', isFavorite: false, bookmarkId: null, date: '2099-01-01T00:00:00Z' }, newer, original];
    await emit('clipboard_changed', 1);
    expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1');
    expect(row('first')).toBe(originalRow);
    expect(list.scrollTop).toBe(20);
    selectFooterFilter('all');
    await waitFor(() => expect(ids()).toEqual(['pinned', 'copy', 'newer', 'first']));
  });

  it('keeps a failed paste write silent without a loading beam or floating caption', async () => {
    await mount('clipboard'); await waitFor(() => expect(row('first')).toBeTruthy());
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => name === 'clipboard_record_use' ? { status: 'failed', copyStatus: 'not_written', code: 'clipboard_write' } : original(name, args));
    await act(async () => { fireEvent.click(row('first').querySelector('.history-row-select')!); });
    expect(document.querySelector('.record-feedback')).toBeNull();
    expect(screen.queryByRole('progressbar')).toBeNull();
  });

  it('places a newly pinned old record ahead of existing pins while a scrolled page defers refresh', async () => {
    records[0].date = '2020-01-01T00:00:00Z';
    const originalDate = records[0].date;
    const view = renderHook(() => useClipboard(true, '', null, () => true));
    await waitFor(() => expect(view.result.current.page.records).toHaveLength(2));
    const queries = calls('clipboard_query').length;
    await act(async () => { await view.result.current.update('first', 'pin'); });
    expect(view.result.current.page.records.map(({ id }) => id)).toEqual(['first', 'pinned']);
    expect(view.result.current.page.records[0].date).toBe(originalDate);
    expect(calls('clipboard_query')).toHaveLength(queries);
    await act(async () => { await view.result.current.update('first', 'pin'); });
    expect(view.result.current.page.records.map(({ id }) => id)).toEqual(['pinned', 'first']);
  });

  it('switches favorite and inclusive text/image/files plus subtype filters and retains the active filter across records sessions', async () => {
    records.push(
      { ...records[0], id: 'picture', kind: 'image', isFavorite: true, bookmarkId: 'bm-1' },
      { ...records[0], id: 'img-file', kind: 'files', text: '["/tmp/shot.png"]', isImageFile: true, isFavorite: false, bookmarkId: null },
      { ...records[0], id: 'link-1', kind: 'text', textSubtype: 'link', text: 'https://example.test/path', isFavorite: false, bookmarkId: null },
      { ...records[0], id: 'email-1', kind: 'text', textSubtype: 'email', text: 'hello@example.test', isFavorite: false, bookmarkId: null },
      { ...records[0], id: 'color-1', kind: 'text', textSubtype: 'color', text: '#ff6b00', isFavorite: false, bookmarkId: null },
    );
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(7));
    selectFooterFilter('files');
    await waitFor(() => expect(ids()).toEqual(['pinned', 'img-file']));
    expect(filterTrigger().dataset.filter).toBe('files');
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(ids()).toEqual(['pinned', 'picture']));
    expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1');
    selectFooterFilter('text');
    await waitFor(() => expect(ids()).toEqual(['first', 'link-1', 'email-1', 'color-1']));
    expect(filterTrigger().dataset.filter).toBe('text');
    expect(document.querySelector('.history-record-count')?.textContent).toBe('4 records');
    selectFooterFilter('link');
    await waitFor(() => expect(ids()).toEqual(['link-1']));
    expect(filterTrigger().dataset.filter).toBe('link');
    selectFooterFilter('email');
    await waitFor(() => expect(ids()).toEqual(['email-1']));
    expect(filterTrigger().dataset.filter).toBe('email');
    selectFooterFilter('color');
    await waitFor(() => expect(ids()).toEqual(['color-1']));
    expect(filterTrigger().dataset.filter).toBe('color');
    selectFooterFilter('image');
    await waitFor(() => expect(ids()).toEqual(['picture', 'img-file']));
    selectFooterFilter('all');
    await waitFor(() => expect(ids()).toEqual(['pinned', 'first', 'picture', 'img-file', 'link-1', 'email-1', 'color-1']));
    expect(filterTrigger().dataset.filter).toBe('all');
    bridge.snapshot.clipboardControls.keepFilterOnHide = true;
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    selectFooterFilter('link');
    await waitFor(() => expect(ids()).toEqual(['link-1']));
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await waitFor(() => expect(ids()).toEqual(['link-1']));
    expect(filterTrigger().dataset.filter).toBe('link');
    expect(document.querySelector('.history-record-count')?.textContent).toBe('1 record');
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(ids()).toEqual(['pinned', 'picture']));
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await waitFor(() => expect(ids()).toEqual(['pinned', 'picture']));
    expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1');
    expect(document.querySelector('.history-record-count')?.textContent).toBe('2 records');
  });

  it('shows shared and relevant shortcuts for each record view', () => {
    const props = { t: translator('en'), snapshot: bridge.snapshot, command: vi.fn(), native: true, active: true, search: { current: null }, total: 1 };
    const view = render(<HistoryFooter {...props} clipboard />);
    const helpButton = screen.getByRole('button', { name: 'Shortcuts' });
    expect(helpButton.hasAttribute('data-tooltip')).toBe(false);
    expect(helpButton.getAttribute('title')).toBeNull();
    fireEvent.mouseOver(helpButton);
    expect(screen.queryByRole('tooltip')).toBeNull();
    fireEvent.click(helpButton);
    expect(screen.queryByRole('tooltip')).toBeNull();
    expect(within(screen.getByRole('dialog', { name: 'Shortcuts' })).getByText('Shortcuts')).toBeTruthy();
    const entries = (name = 'Shortcuts') => Object.fromEntries(Array.from(screen.getByRole('dialog', { name }).querySelectorAll('div'),
      (row) => [row.firstElementChild?.textContent, row.lastElementChild?.textContent]));
    expect(entries()).toMatchObject({ Paste: '↵', Copy: '⌘ C', 'Switch Record': '↑ ↓', 'Open Filter Menu': '⇧ Tab', 'Switch Preview View': 'Tab', 'Scroll Preview': '⌥ ↑ ↓', 'Switch Type or Tag': '← →', 'Quick Paste Top 9 Records': '⌘ 1-9', Preview: 'Space', 'Open Clipboard History': '⌥ C', 'Paste as Plain Text / Path': '⌘ ↵', Translate: '⌘ T', 'Clear History': '⌥ ⌘ ⌫', 'Pin / Unpin Window': '⌥ ⌘ P', 'Hide Window': 'Esc' });
    expect(entries()).not.toHaveProperty('Show Shortcuts');
    expect(entries()).not.toHaveProperty('Extract Text');
    const dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
    expect(dialog.textContent).not.toMatch(/PgUp|PgDn|PageUp|PageDown/);
    expect(dialog.querySelector('.history-shortcuts-header strong')?.textContent).toBe('Shortcuts');
    expect(Array.from(dialog.querySelectorAll('.history-shortcuts-header .history-shortcut-keycap'), (node) => node.textContent)).toEqual(['⌘', 'K']);
    expect(dialog.querySelectorAll('.history-shortcuts-group-title')).toHaveLength(0);
    expect(dialog.querySelectorAll('.history-shortcut-sep')).toHaveLength(0);
    expect(Array.from(dialog.querySelectorAll('.history-shortcuts-group'), (node) => node.getAttribute('aria-label'))).toEqual(['Clipboard', 'Tags', 'Window & Global']);
    expect(Array.from(dialog.querySelectorAll('.history-shortcuts-group'), (group) =>
      Array.from(group.querySelectorAll('.history-shortcut-label'), (node) => node.textContent))).toEqual([
      [
        'Paste', 'Copy', 'Quick Paste Top 9 Records', 'Preview', 'Open Filter Menu', 'Switch Preview View', 'Scroll Preview', 'Switch Type or Tag',
        'Paste as Plain Text / Path', 'Translate', 'Open Link, Email, or File', 'Pin / Unpin', 'Add / Remove Tag', 'Add / Edit Note', 'Delete', 'Clear History',
      ],
      ['Edit Tag in Filter Menu', 'Delete Tag in Filter Menu'],
      ['Open Clipboard History', 'Hide Window', 'Focus Search', 'Switch Record', 'Pin / Unpin Window', 'Open Settings'],
    ]);
    const quickPaste = within(dialog).getByText('Quick Paste Top 9 Records').nextElementSibling!;
    const quickCaps = Array.from(quickPaste.querySelectorAll<HTMLElement>('.history-shortcut-keycap'));
    expect(quickCaps.map((node) => node.textContent)).toEqual(['⌘', '1-9']);
    expect(quickCaps.map((node) => node.dataset.single)).toEqual(['true', undefined]);
    const deleteBmCap = within(dialog).getByText('Delete Tag in Filter Menu').nextElementSibling!.querySelector<HTMLElement>('.history-shortcut-keycap')!;
    expect(deleteBmCap.textContent).toBe('⌫');
    const previewCap = within(dialog).getByText('Preview').nextElementSibling!.querySelector<HTMLElement>('.history-shortcut-keycap')!;
    expect([previewCap.textContent, previewCap.dataset.single]).toEqual(['Space', undefined]);
    const navKeys = within(dialog).getByText('Switch Record').nextElementSibling!;
    expect(Array.from(navKeys.querySelectorAll<HTMLElement>('.history-shortcut-keycap'), (node) => [node.textContent, node.dataset.single])).toEqual([['↑', 'true'], ['↓', 'true']]);
    view.rerender(<HistoryFooter {...props} t={translator('zh-CN')} clipboard />);
    expect(entries('快捷键')).toMatchObject({ '粘贴': '↵', '复制': '⌘ C', '切换记录': '↑ ↓', '打开筛选菜单': '⇧ Tab', '切换预览视图': 'Tab', '预览翻页': '⌥ ↑ ↓', '切换类型或标签': '← →', '快速粘贴前 9 条记录': '⌘ 1-9', '打开链接、邮件或文件': '⌘ O', '隐藏窗口': 'Esc' });
    expect(entries('快捷键')).not.toHaveProperty('显示快捷键');
    expect(Array.from(screen.getByRole('dialog', { name: '快捷键' }).querySelectorAll('.history-shortcuts-group'), (node) => node.getAttribute('aria-label'))).toEqual(['剪贴板', '标签', '窗口与全局']);
    view.rerender(<HistoryFooter {...props} clipboard />);
    expect(entries()).not.toHaveProperty('Save Image');
    expect(entries()).not.toHaveProperty('Quick Translate');
    expect(entries()).not.toHaveProperty('Copy Primary Translation');

    view.rerender(<HistoryFooter {...props} />);
    expect(entries()).toMatchObject({ 'Open Selection': '↵', 'Switch Record': '↑ ↓', 'Quick Translate': '⌥ T', 'Hide Window': 'Esc' });
    expect(entries()).not.toHaveProperty('Switch Type or Bookmark');
    expect(entries()).not.toHaveProperty('Open Clipboard History');
    expect(entries()).not.toHaveProperty('Extract Text');
    expect(entries()).not.toHaveProperty('Copy Primary Translation');

    const preferences = { ...bridge.snapshot.translationPreferences, quickTranslateEnabled: false };
    view.rerender(<HistoryFooter {...props} snapshot={{ ...props.snapshot, translationPreferences: preferences }} />);
    expect(entries()).not.toHaveProperty('Quick Translate');
  });

  it('uses the shared auto-hiding overlay scrollbar for overflowing HotKey popovers in both clipboard and translation views', () => {
    vi.useFakeTimers();
    try {
      const props = { t: translator('en'), snapshot: bridge.snapshot, command: vi.fn(), native: true, active: true, search: { current: null }, total: 1 };
      for (const clipboard of [true, false]) {
        const view = render(<HistoryFooter {...props} clipboard={clipboard} />);
        fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
        const dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
        const scroller = dialog.querySelector<HTMLElement>('.history-shortcuts-scroll')!;
        expect(scroller.dataset.scrollable).toBe('false');
        expect(within(dialog).queryByRole('scrollbar')).toBeNull();

        Object.defineProperties(scroller, {
          clientHeight: { configurable: true, value: 216 },
          scrollHeight: { configurable: true, value: 516 },
        });
        scroller.scrollTop = 0;
        fireEvent.scroll(scroller);

        const scrollbar = within(dialog).getByRole('scrollbar', { name: 'Scroll Shortcuts' });
        expect(scroller.dataset.scrollable).toBe('true');
        expect(scrollbar.getAttribute('aria-valuemax')).toBe('300');
        expect(scrollbar.getAttribute('aria-valuenow')).toBe('0');
        expect(scrollbar.classList.contains('visible')).toBe(true);

        act(() => vi.advanceTimersByTime(1000));
        expect(scrollbar.classList.contains('visible')).toBe(false);

        fireEvent.pointerEnter(scrollbar);
        act(() => vi.advanceTimersByTime(1500));
        expect(scrollbar.classList.contains('visible')).toBe(true);
        fireEvent.pointerLeave(scrollbar);
        act(() => vi.advanceTimersByTime(1000));
        expect(scrollbar.classList.contains('visible')).toBe(false);

        fireEvent.keyDown(scrollbar, { key: 'End' });
        expect(scroller.scrollTop).toBe(0);
        fireEvent.keyDown(scrollbar, { key: 'PageDown' });
        expect(scroller.scrollTop).toBe(216);
        expect(scrollbar.getAttribute('aria-valuenow')).toBe('216');
        expect(scrollbar.classList.contains('visible')).toBe(true);

        const thumb = scrollbar.firstElementChild as HTMLElement;
        fireEvent.pointerDown(thumb, { pointerId: 5, button: 0, clientY: 160 });
        fireEvent.pointerMove(scrollbar, { pointerId: 5, clientY: 110 });
        expect(scroller.scrollTop).toBeLessThan(216);
        act(() => vi.advanceTimersByTime(1500));
        expect(scrollbar.classList.contains('visible')).toBe(true);
        fireEvent.lostPointerCapture(scrollbar, { pointerId: 5 });

        fireEvent.keyDown(scrollbar, { key: 'Home' });
        const beforePageUp = scroller.scrollTop;
        expect(beforePageUp).toBeGreaterThan(0);
        fireEvent.keyDown(scrollbar, { key: 'PageUp' });
        expect(scroller.scrollTop).toBe(0);
        expect(scrollbar.getAttribute('aria-valuenow')).toBe('0');

        view.unmount();
        expect(vi.getTimerCount()).toBe(0);
      }
    } finally { vi.useRealTimers(); }
  });

  it('animates HotKey popover dismissal symmetrically, cancels on reopen, and unmounts immediately on window dismiss or reduced motion', () => {
    vi.useFakeTimers();
    const originalMatchMedia = window.matchMedia;
    let reduced = false;
    window.matchMedia = vi.fn().mockImplementation((query: string) => ({
      matches: query === '(prefers-reduced-motion: reduce)' ? reduced : false,
      media: query,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })) as unknown as typeof window.matchMedia;
    try {
      const searchInput = document.createElement('input');
      document.body.appendChild(searchInput);
      const props = { t: translator('en'), snapshot: bridge.snapshot, command: vi.fn(), native: true, active: true, search: { current: searchInput }, total: 1 };
      const view = render(<HistoryFooter {...props} clipboard />);
      const button = screen.getByRole('button', { name: 'Shortcuts' });

      // Active dismiss enters closing state (hidden from ARIA dialog role) for 120ms, then unmounts.
      fireEvent.click(button);
      const opened = view.container.querySelector<HTMLElement>('.history-shortcuts-panel')!;
      expect(opened).toBeTruthy();
      expect(opened.dataset.closing).toBeUndefined();
      expect(button.getAttribute('aria-expanded')).toBe('true');

      fireEvent.click(button);
      expect(button.getAttribute('aria-expanded')).toBe('false');
      expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
      const closing = view.container.querySelector<HTMLElement>('.history-shortcuts-panel')!;
      expect(closing.dataset.closing).toBe('true');
      expect(closing.getAttribute('aria-hidden')).toBe('true');

      // Reopening mid-close cancels the unmount timer and restores the dialog role.
      act(() => vi.advanceTimersByTime(60));
      fireEvent.click(button);
      expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
      expect(view.container.querySelector<HTMLElement>('.history-shortcuts-panel')?.dataset.closing).toBeUndefined();
      act(() => vi.advanceTimersByTime(200));
      expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();

      // Complete animated close on Escape.
      fireEvent.keyDown(window, { key: 'Escape' });
      expect(view.container.querySelector<HTMLElement>('.history-shortcuts-panel')?.dataset.closing).toBe('true');
      act(() => vi.advanceTimersByTime(120));
      expect(view.container.querySelector('.history-shortcuts-panel')).toBeNull();

      // Window blur, focusSearch (⌘F), and inactive view unmount immediately without a closing ghost.
      fireEvent.click(button);
      fireEvent(window, new Event('blur'));
      expect(view.container.querySelector('.history-shortcuts-panel')).toBeNull();

      fireEvent.click(button);
      fireEvent.keyDown(button, { key: 'f', code: 'KeyF', metaKey: true });
      expect(view.container.querySelector('.history-shortcuts-panel')).toBeNull();

      fireEvent.click(button);
      view.rerender(<HistoryFooter {...props} active={false} clipboard />);
      expect(view.container.querySelector('.history-shortcuts-panel')).toBeNull();
      view.rerender(<HistoryFooter {...props} active clipboard />);

      // Reduced motion skips the close timer and unmounts immediately.
      reduced = true;
      const setTimeoutSpy = vi.spyOn(window, 'setTimeout');
      fireEvent.click(button);
      fireEvent.click(button);
      expect(view.container.querySelector('.history-shortcuts-panel')).toBeNull();
      expect(setTimeoutSpy).not.toHaveBeenCalled();
      setTimeoutSpy.mockRestore();

      view.unmount();
      searchInput.remove();
    } finally {
      window.matchMedia = originalMatchMedia;
      vi.useRealTimers();
    }
  });

  it('renders an icon-only toolbar filter trigger left of pin with a compact menu omitting Only labels', () => {
    const onFilterChange = vi.fn();
    const toolbarProps = { t: translator('en'), snapshot: bridge.snapshot, command: vi.fn(), query: '', onQuery: vi.fn(), search: { current: null } };
    const view = render(<RecordToolbar {...toolbarProps} kind="text" onFilterChange={onFilterChange} />);
    const buttons = Array.from(view.container.querySelectorAll<HTMLButtonElement>('.history-toolbar > button'));
    expect(buttons.map((button) => button.getAttribute('aria-label'))).toEqual(['Filter records: Text', 'Pin window', 'Expand preview']);
    const trigger = buttons[0];
    expect(trigger.classList.contains('history-filter-trigger')).toBe(true);
    expect(trigger.dataset.filter).toBe('text');
    expect(trigger.dataset.filtered).toBe('true');
    expect(trigger.textContent).toBe('');
    expect(trigger.querySelectorAll('svg')).toHaveLength(1);
    expect(trigger.querySelector('.history-filter-chevron')).toBeNull();
    expect(trigger.hasAttribute('data-tooltip')).toBe(false);
    expect(trigger.getAttribute('aria-expanded')).toBe('false');

    fireEvent.click(trigger);
    expect(trigger.getAttribute('aria-expanded')).toBe('true');
    const listbox = screen.getByRole('listbox', { name: 'Filter records' });
    const options = within(listbox).getAllByRole('option');
    expect(options.map((opt) => [opt.dataset.filterOption, opt.textContent])).toEqual([
      ['all', 'All'],
      ['text', 'Text'],
      ['image', 'Images'],
      ['files', 'Files'],
      ['link', 'Links'],
      ['email', 'Emails'],
      ['color', 'Colors'],
      ['bookmark:bm-1', 'Tag 1'],
    ]);
    expect(listbox.querySelectorAll('[role=separator]')).toHaveLength(2);
    expect(options.find((opt) => opt.dataset.filterOption === 'text')?.getAttribute('aria-selected')).toBe('true');
    const linkOption = options.find((opt) => opt.dataset.filterOption === 'link');
    expect(linkOption?.querySelector('svg[data-icon="web-url"]')).toBeTruthy();
    expect(linkOption?.querySelector('svg.lucide-link')).toBeNull();
    expect(options.find((opt) => opt.dataset.filterOption === 'email')?.querySelector('svg.lucide-mail')).toBeTruthy();

    fireEvent.click(options.find((opt) => opt.dataset.filterOption === 'link')!);
    expect(onFilterChange).toHaveBeenLastCalledWith(null, 'link');
    expect(screen.queryByRole('listbox')).toBeNull();

    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole('option', { name: 'Colors' }));
    expect(onFilterChange).toHaveBeenLastCalledWith(null, 'color');

    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole('option', { name: 'Tag 1' }));
    expect(onFilterChange).toHaveBeenLastCalledWith('bm-1', null);

    // Selecting the already-active option closes without redundant callback and zh-CN labels omit "仅".
    const callCount = onFilterChange.mock.calls.length;
    view.rerender(<RecordToolbar {...toolbarProps} t={translator('zh-CN')} kind={null} onFilterChange={onFilterChange} />);
    expect(trigger.dataset.filter).toBe('all');
    expect(trigger.dataset.filtered).toBeUndefined();
    expect(trigger.querySelector<HTMLElement>('.history-symbol')?.dataset.symbol).toBe('list.bullet');
    fireEvent.click(trigger);
    expect(within(screen.getByRole('listbox', { name: '筛选记录' })).getAllByRole('option').map((opt) => opt.textContent)).toEqual([
      '全部', '文本', '图片', '文件', '链接', '邮箱', '色值', 'Tag 1',
    ]);
    fireEvent.click(screen.getByRole('option', { name: '全部' }));
    expect(onFilterChange).toHaveBeenCalledTimes(callCount);
    view.unmount();

    // Clipboard footer omits filter controls; non-clipboard footer keeps a single Favorites button.
    const footerProps = { t: translator('en'), snapshot: bridge.snapshot, command: vi.fn(), native: true, active: true, search: { current: null } };
    const footerView = render(<HistoryFooter {...footerProps} total={42} clipboard />);
    expect(footerView.container.querySelector('.history-filter-trigger')).toBeNull();
    expect(footerView.container.querySelector('.history-filters')).toBeNull();
    footerView.rerender(<HistoryFooter {...footerProps} total={5} onFavorites={vi.fn()} />);
    expect(footerView.container.querySelector('.history-filter-trigger')).toBeNull();
    expect(screen.getByRole('button', { name: 'Tagged records' })).toBeTruthy();
  });

  it('queries authoritative type counts and isolates cached bookmark pages by group without switch activity', async () => {
    records.push({ ...records[0], id: 'picture', kind: 'image', isFavorite: true, bookmarkId: 'bm-1', text: 'Saved image' });
    const hook = renderHook(({ kind, bookmarkId }) => useClipboard(true, '', bookmarkId, undefined, kind), { initialProps: { kind: null as ClipboardKind | null, bookmarkId: null as string | null } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(3));
    hook.rerender({ kind: 'image', bookmarkId: null });
    expect(hook.result.current.showActivity).toBe(false);
    await waitFor(() => expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['picture']));
    await waitFor(() => {
      expect(hook.result.current.loading).toBe(false);
      expect(hook.result.current.page.totalRecords).toBe(1);
    });
    expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: '', favoritesOnly: false, kind: 'image', cursor: null });
    const queries = calls('clipboard_query').length;
    hook.rerender({ kind: null, bookmarkId: 'bm-1' });
    await waitFor(() => expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['pinned', 'picture']));
    expect(hook.result.current.page.totalRecords).toBe(2);
    hook.rerender({ kind: 'files', bookmarkId: null });
    await waitFor(() => expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['pinned']));
    expect(hook.result.current.page.totalRecords).toBe(1);
    const afterUncached = calls('clipboard_query').length;
    expect(afterUncached).toBe(queries + 2);
    hook.rerender({ kind: null, bookmarkId: 'bm-1' });
    expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['pinned', 'picture']);
    hook.rerender({ kind: 'image', bookmarkId: null });
    expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['picture']);
    hook.rerender({ kind: null, bookmarkId: null });
    expect(hook.result.current.page.records).toHaveLength(3);
    expect(calls('clipboard_query')).toHaveLength(afterUncached);
  });

  it('patches cached type totals independently when a favorite changes during deferred scrolling', async () => {
    records.push({ ...records[0], id: 'picture', kind: 'image', isFavorite: true, bookmarkId: 'bm-1', text: 'Saved image' });
    const hook = renderHook(({ kind }) => useClipboard(true, '', null, () => true, kind), { initialProps: { kind: null as ClipboardKind | null } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(3));
    hook.rerender({ kind: 'files' });
    await waitFor(() => expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['pinned']));
    hook.rerender({ kind: 'image' });
    await waitFor(() => expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['picture']));
    await act(async () => hook.result.current.update('picture', 'favorite'));
    expect(hook.result.current.page.totalRecords).toBe(1);
    hook.rerender({ kind: 'files' });
    expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['pinned']);
    expect(hook.result.current.page.totalRecords).toBe(1);
    hook.rerender({ kind: null });
    expect(hook.result.current.page.totalRecords).toBe(3);
    expect(hook.result.current.page.records.find(({ id }) => id === 'picture')?.isFavorite).toBe(false);
  });

  it('rejects late type responses and uses the current type in search and cursor requests', async () => {
    records.push({ ...records[0], id: 'picture', kind: 'image', text: 'Saved image' });
    let finish: (value: ClipboardPage) => void = () => {};
    queryHandler = async (request) => request.kind === 'image' ? new Promise((resolve) => { finish = resolve; }) : { ...page(request.query, request.favoritesOnly, request.kind), cursor, hasMore: !request.cursor };
    const hook = renderHook(({ kind, query }) => useClipboard(true, query, null, undefined, kind), { initialProps: { kind: null as ClipboardKind | null, query: '' } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(3));
    hook.rerender({ kind: 'image', query: '' });
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ kind: 'image' }));
    hook.rerender({ kind: 'text', query: 'Saved' });
    await waitFor(() => expect(hook.result.current.displayReady).toBe(true));
    expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['first']);
    await act(async () => finish(page('', false, 'image')));
    expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['first']);
    await act(async () => hook.result.current.loadMore());
    expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: 'Saved', favoritesOnly: false, kind: 'text', cursor });
  });

  it('preserves independent scroll positions for type and bookmark combinations, retains bookmark filter and resets query and scroll per session', () => {
    const element = document.createElement('div');
    Object.defineProperties(element, { clientHeight: { value: 100 }, scrollHeight: { value: 2000 } });
    element.scrollTo = vi.fn((options?: ScrollToOptions | number, y?: number) => { element.scrollTop = typeof options === 'number' ? y ?? 0 : options?.top ?? 0; });
    const hook = renderHook(
      ({ kind, session, keepQuery }) => useRecordBrowser(session, true, { current: element }, () => true, () => undefined, kind, undefined, keepQuery),
      { initialProps: { kind: null as ClipboardKind | null, session: 1, keepQuery: false } },
    );
    element.scrollTop = 320;
    act(() => hook.result.current.remember());
    hook.rerender({ kind: 'image', session: 1, keepQuery: false });
    expect(element.scrollTop).toBe(0);
    element.scrollTop = 120;
    act(() => hook.result.current.setBookmarkId('bm-1'));
    expect(element.scrollTop).toBe(0);
    element.scrollTop = 45;
    act(() => hook.result.current.remember());
    hook.rerender({ kind: null, session: 1, keepQuery: false });
    expect(element.scrollTop).toBe(0);
    act(() => hook.result.current.setBookmarkId(null));
    expect(element.scrollTop).toBe(320);
    hook.rerender({ kind: 'image', session: 1, keepQuery: false });
    expect(element.scrollTop).toBe(120);
    hook.rerender({ kind: 'image', session: 2, keepQuery: false });
    expect(element.scrollTop).toBe(0);
    hook.rerender({ kind: null, session: 2, keepQuery: false });
    expect(element.scrollTop).toBe(0);
    act(() => hook.result.current.setBookmarkId('bm-1'));
    act(() => hook.result.current.setQuery('needle'));
    element.scrollTop = 180;
    act(() => hook.result.current.remember());
    hook.rerender({ kind: null, session: 3, keepQuery: false });
    expect(hook.result.current.bookmarkId).toBe('bm-1');
    expect(hook.result.current.query).toBe('');
    expect(element.scrollTop).toBe(0);

    // With keepQueryOnReset=true, query survives session reset while scroll still resets.
    act(() => hook.result.current.setQuery('retained'));
    element.scrollTop = 200;
    act(() => hook.result.current.remember());
    hook.rerender({ kind: null, session: 4, keepQuery: true });
    expect(hook.result.current.query).toBe('retained');
    expect(element.scrollTop).toBe(0);
    act(() => hook.result.current.resetBookmark());
    expect(hook.result.current.bookmarkId).toBeNull();
  });

  it('retains both query and active filter by default across hide/reopen and resets them when disabled', async () => {
    records.push({ ...records[0], id: 'img-1', kind: 'image', text: 'Only image', isFavorite: false });
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    const view = await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));
    selectFooterFilter('image');
    await waitFor(() => expect(ids()).toEqual(['img-1']));
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'Only' } });
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: 'Only', favoritesOnly: false, kind: 'image', cursor: null }));

    await windowState({ clipboardVisible: false, clipboardExtent: 0, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await windowState({ clipboardVisible: true, clipboardExtent: bridge.snapshot.window.clipboardWidth, recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    expect(filterTrigger().dataset.filter).toBe('image');
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('Only');

    await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, keepSearchOnHide: false, keepFilterOnHide: false });
    await windowState({ clipboardVisible: false, clipboardExtent: 0, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await windowState({ clipboardVisible: true, clipboardExtent: bridge.snapshot.window.clipboardWidth, recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    expect(filterTrigger().dataset.filter).toBe('all');
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('');
    await waitFor(() => expect(listRows()).toHaveLength(3));

    // Also resets bookmark filter on legacy window://visibility when recordsSession is undefined and retention is disabled.
    view.unmount();
    bridge.snapshot.window.recordsSession = undefined;
    bridge.snapshot.clipboardControls.keepSearchOnHide = false;
    bridge.snapshot.clipboardControls.keepFilterOnHide = false;
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1'));
    await emit('window://visibility', { label: 'clipboard', visible: false });
    expect(filterTrigger().dataset.filter).toBe('all');
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('');
  });

  it.each(['list', 'search'] as const)('retains type and favorites filters across hide/reopen while clearing search, resetting scroll and applying %s opening focus', async (openingFocus) => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = openingFocus;
    bridge.snapshot.clipboardControls.keepSearchOnHide = false;
    bridge.snapshot.clipboardControls.keepFilterOnHide = true;
    records = [
      { ...records[0], id: 'link-top', kind: 'text', textSubtype: 'link', text: 'https://alpha.example.test', isFavorite: false, isPinned: false },
      { ...records[0], id: 'link-match', kind: 'text', textSubtype: 'link', text: 'https://needle.example.test', isFavorite: false, isPinned: false },
      { ...records[0], id: 'fav-top', kind: 'text', text: 'Favorite note', isFavorite: true, isPinned: false },
      { ...records[1], id: 'pinned', isFavorite: true, isPinned: true },
    ];
    let holdUnfiltered = false;
    let finishUnfiltered: ((value: ClipboardPage) => void) | null = null;
    queryHandler = async (request) => {
      if (request.kind === 'link' && request.query === '' && holdUnfiltered) {
        return new Promise((resolve) => { finishUnfiltered = resolve; });
      }
      return page(request.query, request.favoritesOnly, request.kind);
    };
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(4));
    selectFooterFilter('link');
    await waitFor(() => expect(ids()).toEqual(['link-top', 'link-match']));
    const list = document.querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(list, { clientHeight: { configurable: true, value: 100 }, scrollHeight: { configurable: true, value: 1000 } });
    list.scrollTop = 240;
    fireEvent.scroll(list);
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'needle' } });
    await waitFor(() => expect(ids()).toEqual(['link-match']));

    // Pause the unfiltered link query on hide so we verify no stale search rows or empty state flash before it resolves.
    holdUnfiltered = true;
    await windowState({ clipboardVisible: false, clipboardExtent: 0, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await windowState({ clipboardVisible: true, clipboardExtent: bridge.snapshot.window.clipboardWidth, recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });

    expect(filterTrigger().dataset.filter).toBe('link');
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('');
    expect(listRows()).toHaveLength(0);
    expect(document.querySelector('.clipboard-empty')).toBeNull();
    expect(document.querySelector('.clipboard-panel')?.hasAttribute('data-focus-ready')).toBe(false);

    holdUnfiltered = false;
    await act(async () => finishUnfiltered?.(page('', false, 'link')));
    await waitFor(() => expect(ids()).toEqual(['link-top', 'link-match']));
    expect(list.scrollTop).toBe(0);
    expect(document.activeElement).toBe(
      openingFocus === 'list'
        ? row('link-top').querySelector('.history-row-select')
        : screen.getByRole('searchbox'),
    );

    // Also verify empty retained filter falls back focus safely to search.
    selectFooterFilter('color');
    await waitFor(() => expect(document.querySelector('.clipboard-empty')).toBeTruthy());
    await windowState({ clipboardVisible: false, clipboardExtent: 0, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await windowState({ clipboardVisible: true, clipboardExtent: bridge.snapshot.window.clipboardWidth, recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    expect(filterTrigger().dataset.filter).toBe('color');
    expect(document.activeElement).toBe(screen.getByRole('searchbox'));
  });

  it('retains a non-all filter after 20s hibernation and refreshes it on reopen after background capture', async () => {
    bridge.snapshot.clipboardControls.keepFilterOnHide = true;
    records = [
      { ...records[0], id: 'img-1', kind: 'image', text: 'First image', isFavorite: false, isPinned: false },
      { ...records[0], id: 'txt-1', kind: 'text', text: 'Plain text', isFavorite: false, isPinned: false },
    ];
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    selectFooterFilter('image');
    await waitFor(() => expect(ids()).toEqual(['img-1']));

    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      await windowState({ clipboardVisible: false, clipboardExtent: 0, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
      records.unshift({ ...records[0], id: 'img-2', kind: 'image', text: 'Captured image', isFavorite: false, isPinned: false });
      await emit('clipboard_changed', 1);
      act(() => { vi.advanceTimersByTime(20_000); });
    } finally {
      vi.useRealTimers();
    }

    await windowState({ clipboardVisible: true, clipboardExtent: bridge.snapshot.window.clipboardWidth, recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    await waitFor(() => expect(ids()).toEqual(['img-2', 'img-1']));
    expect(filterTrigger().dataset.filter).toBe('image');
    expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: '', favoritesOnly: false, kind: 'image', cursor: null });
  });

  it('retains the active filter on legacy window://visibility resets when recordsSession is absent', async () => {
    bridge.snapshot.window.recordsSession = undefined;
    bridge.snapshot.clipboardControls.keepSearchOnHide = false;
    bridge.snapshot.clipboardControls.keepFilterOnHide = true;
    records.push({ ...records[0], id: 'img-1', kind: 'image', text: 'Only image', isFavorite: false });
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));
    selectFooterFilter('image');
    await waitFor(() => expect(ids()).toEqual(['img-1']));
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'Only' } });
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: 'Only', favoritesOnly: false, kind: 'image', cursor: null }));
    await emit('window://visibility', { label: 'clipboard', visible: false });
    await waitFor(() => expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe(''));
    expect(filterTrigger().dataset.filter).toBe('image');
    await waitFor(() => expect(ids()).toEqual(['img-1']));
  });
});

describe('clipboard text processing', () => {
  it('exposes context-menu Translate only for non-empty text records and omits inline row actions', async () => {
    records = [
      { ...records[0], isFavorite: true },
      { ...records[0], id: 'ordinary' },
      { ...records[0], id: 'blank', text: '   ', isFavorite: true },
      { ...records[0], id: 'text-image', kind: 'image', isFavorite: true },
      { ...records[0], id: 'ordinary-image', kind: 'image' },
      { ...records[1] },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    for (const id of ['first', 'ordinary', 'blank', 'text-image', 'ordinary-image', 'pinned']) {
      expect(row(id).querySelector('.history-row-heading')).toBeNull();
      expect(row(id).querySelector('.history-row-actions')).toBeNull();
      expect(row(id).querySelector('time')).toBeNull();
      expect(within(row(id)).queryByRole('button', { name: 'Translate' })).toBeNull();
      expect(within(row(id)).queryByRole('button', { name: 'Extract text' })).toBeNull();
    }
    const menuItems = (id: string) => {
      fireEvent.contextMenu(row(id));
      const labels = screen.getAllByRole('menuitem').map((item) => item.querySelector('.record-menu-label')?.textContent?.trim());
      fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
      return labels;
    };
    expect(menuItems('first')).toContain('Translate');
    expect(menuItems('ordinary')).toContain('Translate');
    for (const id of ['text-image', 'ordinary-image', 'blank', 'pinned']) {
      expect(menuItems(id)).not.toContain('Translate');
      expect(menuItems(id)).not.toContain('Extract Text');
    }
    expect(calls('clipboard_record_has_text')).toHaveLength(0);
    selectFooterFilter('bookmark:bm-1');
    selectFooterFilter('all');
    expect(menuItems('first')).toContain('Translate');
  });

  it('omits OCR and Translate actions for all file records including single image files while rendering single-line borderless thumbnail + filename', async () => {
    records = ['image-file', 'blank-file', 'document-file', 'multiple-files'].map((id) => ({ ...records[0], id, kind: 'files' }));
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name !== 'clipboard_files') return original(name, args);
      const { recordId } = args as { recordId: string };
      if (recordId === 'image-file') {
        return [{ path: '/Users/apple/Desktop/Screenshots/IMG_01.png', name: 'IMG_01.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }];
      }
      return Array.from({ length: recordId === 'multiple-files' ? 2 : 1 }, (_, i) => ({ path: `/synthetic/${i}`, name: String(i), exists: true, isDir: false, isImage: recordId !== 'document-file', iconDataUrl: null }));
    });
    await mount('clipboard');
    await waitFor(() => expect(row('image-file').querySelector('.clipboard-file-thumb img')).toBeTruthy());
    expect(row('image-file').querySelector('.clipboard-image-preview')).toBeNull();
    expect(row('image-file').querySelector('.clipboard-files')?.getAttribute('data-file-kind')).toBe('image-file');
    expect(row('image-file').querySelector('.clipboard-file-name')?.textContent).toBe('IMG_01.png');
    expect(row('image-file').querySelector('.clipboard-file-path-dir')).toBeNull();
    expect(row('image-file').querySelector('.clipboard-file')?.getAttribute('title')).toBeNull();
    expect(row('image-file').querySelectorAll('[title]')).toHaveLength(0);
    for (const id of ['image-file', 'blank-file', 'document-file', 'multiple-files']) {
      expect(within(row(id)).queryByRole('button', { name: 'Translate' })).toBeNull();
      expect(within(row(id)).queryByRole('button', { name: 'Extract text' })).toBeNull();
    }
    expect(calls('clipboard_record_has_text')).toHaveLength(0);
    // Context menu also omits Translate and Extract Text for file records.
    for (const id of ['image-file', 'document-file']) {
      fireEvent.contextMenu(row(id));
      const menu = screen.getByRole('menu');
      expect(within(menu).queryByRole('menuitem', { name: /Translate/i })).toBeNull();
      expect(within(menu).queryByRole('menuitem', { name: /Extract text/i })).toBeNull();
      fireEvent.pointerDown(document.body);
    }
  });

  it('rechecks image files after reopening and switches single-line thumbnail back to file icon when the file changes or disappears', async () => {
    records = [{ ...records[0], id: 'image-file', kind: 'files' }];
    let isImage = true, missing = false;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_files') return [{ path: '/synthetic/file', name: 'file', exists: !missing, isDir: false, isImage, iconDataUrl: null }];
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('image-file').querySelector('.clipboard-file-thumb img')).toBeTruthy());
    expect(within(row('image-file')).queryByRole('button', { name: 'Extract text' })).toBeNull();
    expect(within(row('image-file')).queryByRole('button', { name: 'Translate' })).toBeNull();
    const reopen = async (update: () => void) => {
      await windowState({ clipboardVisible: false, clipboardExtent: 0 });
      update();
      await windowState({ clipboardVisible: true, clipboardExtent: bridge.snapshot.window.clipboardWidth });
    };
    await reopen(() => { isImage = false; });
    await waitFor(() => expect(row('image-file').querySelector('.clipboard-row-icon[data-file-icon="file"]')).toBeTruthy());
    expect(row('image-file').querySelector('.clipboard-file-thumb')).toBeNull();
    await reopen(() => { isImage = true; });
    await waitFor(() => expect(row('image-file').querySelector('.clipboard-file-thumb img')).toBeTruthy());
    await reopen(() => { missing = true; });
    await waitFor(() => expect(row('image-file').querySelector('.clipboard-file[data-missing="true"]')).toBeTruthy());
    expect(row('image-file').querySelector('.clipboard-row-icon[data-file-icon="file"]')).toBeTruthy();
    expect(row('image-file').querySelector('.clipboard-row-icon-missing')).toBeNull();
    expect(calls('clipboard_record_has_text')).toHaveLength(0);
    expect(calls('clipboard_files')).toHaveLength(4);
  });

  it('applies user-configured image height to clipboard images while keeping single image files compact single-line thumbnails', async () => {
    records = [
      { ...records[0], id: 'img-rec', kind: 'image' },
      { ...records[0], id: 'file-img', kind: 'files' },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_files') {
        return [{ path: '/synthetic/photo.png', name: 'photo.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }];
      }
      return original(name, args);
    });
    await mount('clipboard');

    const panel = document.querySelector<HTMLElement>('.clipboard-panel')!;
    expect(panel.style.getPropertyValue('--clipboard-image-height')).toBe('50px');
    await waitFor(() => {
      const img = row('img-rec').querySelector<HTMLImageElement>('.clipboard-image-preview img');
      const fileThumb = row('file-img').querySelector<HTMLImageElement>('.clipboard-file-thumb img');
      expect(img?.getAttribute('src')).toContain('&h=50');
      expect(fileThumb?.getAttribute('src')).toContain('w=44&h=44&fit=cover&trim=1');
    });

    await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, imageHeight: 140 });
    expect(panel.style.getPropertyValue('--clipboard-image-height')).toBe('140px');
    await waitFor(() => {
      const img = row('img-rec').querySelector<HTMLImageElement>('.clipboard-image-preview img');
      const fileThumb = row('file-img').querySelector<HTMLImageElement>('.clipboard-file-thumb img');
      expect(img?.getAttribute('src')).toContain('&h=140');
      expect(fileThumb?.getAttribute('src')).toContain('w=44&h=44&fit=cover&trim=1');
    });

    // Out-of-range values fall back safely to default 50px.
    await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, imageHeight: 999 });
    expect(panel.style.getPropertyValue('--clipboard-image-height')).toBe('50px');
  });

  it('keeps text translation available without image OCR capability and does not probe images', async () => {
    bridge.snapshot.capabilities.imageOcr = false;
    records = [{ ...records[0], isFavorite: true }, { ...records[0], id: 'picture', kind: 'image', isFavorite: true }];
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    fireEvent.contextMenu(row('first'));
    expect(screen.getByRole('menuitem', { name: 'Translate' })).toBeTruthy();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    fireEvent.contextMenu(row('picture'));
    expect(screen.queryByRole('menuitem', { name: 'Translate' })).toBeNull();
    expect(screen.queryByRole('menuitem', { name: 'Extract Text' })).toBeNull();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(calls('clipboard_record_has_text')).toHaveLength(0);
  });

  it('never exposes row, context menu, or Cmd+T translation on image records and never probes OCR from the list', async () => {
    records = [
      { ...records[0], id: 'picture', kind: 'image' },
      { ...records[0], id: 'blank', kind: 'image', text: 'Image', imageTextEmpty: true },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('picture')).toBeTruthy());
    await act(async () => {});
    expect(calls('clipboard_record_has_text')).toHaveLength(0);
    expect(calls('clipboard_record_process')).toHaveLength(0);
    for (const id of ['picture', 'blank']) {
      expect(within(row(id)).queryByRole('button', { name: 'Extract text' })).toBeNull();
      expect(within(row(id)).queryByRole('button', { name: 'Translate' })).toBeNull();
      fireEvent.contextMenu(row(id));
      expect(screen.queryByRole('menuitem', { name: 'Extract Text' })).toBeNull();
      expect(screen.queryByRole('menuitem', { name: 'Translate' })).toBeNull();
      fireEvent.keyDown(document.activeElement!, { key: 'Escape', code: 'Escape' });
      fireEvent.focus(row(id).querySelector('button')!);
      fireEvent.keyDown(row(id).querySelector('button')!, { key: 't', code: 'KeyT', metaKey: true });
      await emit('clipboard_translate_requested', null);
    }
    expect(calls('clipboard_record_process')).toHaveLength(0);
    expect(calls('clipboard_record_use')).toHaveLength(0);
    expect(screen.queryByText('No text recognized')).toBeNull();
    expect(screen.queryByText('未识别到文字')).toBeNull();
  });

  it('opens the highlighted record note from search and leaves typing in the editor alone', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    const search = screen.getByRole('searchbox');
    fireEvent.mouseMove(row('pinned'));
    fireEvent.keyDown(search, { key: 'n', code: 'KeyN', metaKey: true });
    const editor = await screen.findByRole('dialog', { name: 'Note' });
    expect(calls('clipboard_record_detail').at(-1)?.[1]).toEqual({ recordId: 'pinned' });
    fireEvent.keyDown(await within(editor).findByRole('textbox', { name: 'Title' }), { key: 't', code: 'KeyT', metaKey: true });
    expect(calls('clipboard_record_process')).toHaveLength(0);
  });

  it('uses eligible text records for Translate while keeping images silent and ignoring IME, disabled, and busy shortcuts', async () => {
    records = [
      { ...records[0] },
      { ...records[0], id: 'picture', kind: 'image', text: 'Example image' },
      { ...records[0], id: 'second', kind: 'text', text: 'Second text line' },
    ];
    let finish: () => void = () => {};
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_process') return new Promise<void>((resolve) => { finish = resolve; });
      return original(name, args);
    });
    await mount('clipboard');
    const search = screen.getByRole('searchbox');
    await waitFor(() => expect(row('picture')).toBeTruthy());
    expect(within(row('picture')).queryByRole('button', { name: 'Translate' })).toBeNull();
    const press = (key: string, options = {}) => fireEvent.keyDown(search, { key, code: `Key${key}`, metaKey: true, ...options });
    press('T', { isComposing: true });
    expect(calls('clipboard_record_process')).toHaveLength(0);
    press('T');
    expect(calls('clipboard_record_process').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'translate' });
    press('T');
    expect(calls('clipboard_record_process')).toHaveLength(1);
    await act(async () => finish());
    fireEvent.change(search, { target: { value: 'Example image' } });
    await waitFor(() => expect(row('picture').hasAttribute('data-keyboard-current')).toBe(true));
    press('T');
    expect(calls('clipboard_record_process')).toHaveLength(1);
    fireEvent.change(search, { target: { value: 'Second text line' } });
    await waitFor(() => expect(row('second').hasAttribute('data-keyboard-current')).toBe(true));
    const { shortcuts } = bridge.snapshot.clipboardControls;
    await emit('clipboard_controls_changed', { shortcuts: { ...shortcuts, translate: { ...shortcuts.translate, enabled: false } } });
    press('T');
    expect(calls('clipboard_record_process')).toHaveLength(1);
    await emit('clipboard_controls_changed', { shortcuts });
    press('T');
    expect(calls('clipboard_record_process').at(-1)?.[1]).toEqual({ recordId: 'second', action: 'translate' });
    await act(async () => finish());
  });

  it('routes the local Translate key to the selected text record, stays silent on images, and never runs while composing or when a context menu is open', async () => {
    records = [{ ...records[0] }, { ...records[0], id: 'picture', kind: 'image' }];
    await mount('clipboard');
    const search = screen.getByRole('searchbox');
    await waitFor(() => expect(row('picture')).toBeTruthy());
    search.focus();
    fireEvent.compositionStart(search);
    fireEvent.keyDown(search, { key: 't', code: 'KeyT', metaKey: true });
    fireEvent.compositionEnd(search);
    expect(calls('clipboard_record_process')).toHaveLength(0);
    fireEvent.contextMenu(row('picture'));
    expect(screen.queryByRole('menuitem', { name: 'Translate' })).toBeNull();
    fireEvent.keyDown(window, { key: 't', code: 'KeyT', metaKey: true });
    expect(calls('clipboard_record_process')).toHaveLength(0);
    expect(screen.getByRole('menu')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    row('picture').focus();
    fireEvent.keyDown(row('picture'), { key: 't', code: 'KeyT', metaKey: true });
    expect(calls('clipboard_record_process')).toHaveLength(0);
    row('first').focus();
    fireEvent.keyDown(row('first'), { key: 't', code: 'KeyT', metaKey: true });
    expect(calls('clipboard_record_process')[0]?.[1]).toEqual({ recordId: 'first', action: 'translate' });
  });

  it('dispatches text translation by record ID while omitting menu translation on images', async () => {
    records = [{ ...records[0] }, { ...records[0], id: 'picture', kind: 'image' }];
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    fireEvent.contextMenu(row('first'));
    await act(async () => fireEvent.click(screen.getByRole('menuitem', { name: 'Translate' })));
    fireEvent.contextMenu(row('picture'));
    expect(screen.queryByRole('menuitem', { name: 'Translate' })).toBeNull();
    expect(calls('clipboard_record_process').map(([, args]) => args)).toEqual([{ recordId: 'first', action: 'translate' }]);
    expect(calls('clipboard_record_use')).toHaveLength(0);
    expect(document.querySelector('.record-feedback')).toBeNull();
  });

  it('keeps text processing failures silent and allows another attempt', async () => {
    records = [{ ...records[0], kind: 'text', isFavorite: true }];
    let fail = true;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_process') { if (fail) throw new Error('synthetic_failure'); return; }
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    const triggerTranslate = async () => {
      fireEvent.contextMenu(row('first'));
    await act(async () => fireEvent.click(screen.getByRole('menuitem', { name: 'Translate' })));
      fireEvent.contextMenu(row('first'));
      expect((screen.getByRole('menuitem', { name: 'Translate' }) as HTMLButtonElement).disabled).toBe(false);
      fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    };
    await triggerTranslate();
    expect(document.querySelector('.record-feedback')).toBeNull();
    fail = false;
    await triggerTranslate();
    expect(document.querySelector('.record-feedback')).toBeNull();
    expect(calls('clipboard_record_process')).toHaveLength(2);
  });

  it('releases processing controls after another allowed clipboard operation while Translate is pending', async () => {
    records = [{ ...records[0], isFavorite: true }];
    let finish: () => void = () => {};
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_process') return new Promise<void>((resolve) => { finish = resolve; });
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await act(async () => fireEvent.click(row('first').querySelector('.history-row-select')!));
    await act(async () => finish());
    fireEvent.contextMenu(row('first'));
    expect((screen.getByRole('menuitem', { name: 'Translate' }) as HTMLButtonElement).disabled).toBe(false);
    expect(document.querySelector('.record-feedback')).toBeNull();
  });

  it('blocks repeat processing while pending and clears stale feedback when leaving the view', async () => {
    records = [{ ...records[0], isFavorite: true }];
    let reject: (reason: Error) => void = () => {};
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => name === 'clipboard_record_process' ? new Promise((_, rejectRequest) => { reject = rejectRequest; }) : original(name, args));
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(1));
    clickRowMenu('first', 'Translate');
    fireEvent.contextMenu(row('first'));
    const pendingItem = screen.getByRole('menuitem', { name: 'Translate' }) as HTMLButtonElement;
    expect(pendingItem.disabled).toBe(true);
    fireEvent.click(pendingItem);
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(calls('clipboard_record_process')).toHaveLength(1);
    await windowState({ clipboardVisible: false, clipboardExtent: 0 });
    await act(async () => reject(new Error('late_failure')));
    await windowState({ clipboardVisible: true, clipboardExtent: bridge.snapshot.window.clipboardWidth });
    expect(document.querySelector('.record-feedback')).toBeNull();
    fireEvent.contextMenu(row('first'));
    expect((screen.getByRole('menuitem', { name: 'Translate' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('keeps active filters on Translate without keeping pressed state on the list row and exits detail translate on first Escape from list', async () => {
    records = [
      { id: 'picture', kind: 'image', text: 'Image', date: '2026-11-14T12:00:00Z', isFavorite: false, isPinned: false },
      { id: 'pinned', kind: 'text', text: 'Pinned text', date: '2026-11-14T11:00:00Z', isFavorite: true, isPinned: true },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('pinned')).toBeTruthy());
    selectFooterFilter('text');
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'pinned' } });
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ query: 'pinned', kind: 'text' }));
    clickRowMenu('pinned', 'Translate');
    await waitFor(() => expect(calls('clipboard_record_process').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'translate' }));
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('pinned');
    expect(filterTrigger().dataset.filter).toBe('text');

    // List row never holds sustained pressed highlight or pins its action bar open.
    await windowState({ clipboardDetailVisible: true, clipboardDetailTranslate: true, clipboardDetailId: 'pinned' });
    expect(row('pinned').dataset.translating).toBeUndefined();

    // First Escape from clipboard list exits Translate detail mode without hiding clipboard; second Escape hides clipboard.
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(calls('clipboard_detail_mode_exit')).toHaveLength(1));
    expect(calls('window_hide')).toHaveLength(0);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'clipboard' }));
  });
});

describe('database clipboard history', () => {
  it('disables unavailable menu paste while keeping focus navigation available', async () => {
    bridge.snapshot.capabilities.autoPaste = false;
    bridge.snapshot.capabilities.clipboardWrite = false;
    await mount('clipboard'); await waitFor(()=>expect(row('first')).toBeTruthy());
    fireEvent.contextMenu(row('first'));
    const paste = screen.getByRole('menuitem', { name: 'Paste' });
    expect(paste).toHaveProperty('disabled', true);
    expect(paste.querySelector('kbd')).toBeNull();
    expect(screen.getByRole('menuitem', { name: 'Paste as Plain Text' })).toHaveProperty('disabled', true);
    expect(screen.queryByRole('menuitem',{name:'Extract Text'})).toBeNull();
    fireEvent.click(paste);
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('marks a right-click target without changing the selected record and clears it on dismiss', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    fireEvent.focus(row('first').querySelector('button')!);
    fireEvent.contextMenu(row('pinned'));
    expect(row('pinned').classList.contains('context-target')).toBe(true);
    expect(row('first').querySelector('button')?.getAttribute('aria-pressed')).toBe('true');
    expect(row('pinned').querySelector('button')?.getAttribute('aria-pressed')).toBe('false');
    fireEvent.pointerDown(document.body);
    expect(row('pinned').classList.contains('context-target')).toBe(false);
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('omits Translate from image context menus without affecting paste or other record actions', async () => {
    records = [{ ...records[0], kind: 'image' }];
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    expect(within(row('first')).queryByRole('button', { name: 'Translate' })).toBeNull();
    fireEvent.contextMenu(row('first'));
    expect(screen.queryByRole('menuitem', { name: 'Extract Text' })).toBeNull();
    expect(screen.queryByRole('menuitem', { name: 'Translate' })).toBeNull();
    expect(calls('clipboard_record_process')).toHaveLength(0);
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('triggers text translation from the right-click menu without racing detail selection and omits blank/file records', async () => {
    records = [
      { ...records[0], id: 'first', kind: 'text', text: 'First text record' },
      { ...records[0], id: 'second', kind: 'text', text: 'Second text record' },
      { ...records[0], id: 'blank', kind: 'text', text: '   \n\t  ' },
      { ...records[1], id: 'files-row', kind: 'files', isPinned: false },
    ];
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.recordsBrowsing = true;
    await mount('clipboard');
    await waitFor(() => expect(row('second')).toBeTruthy());

    // Whitespace-only text and file records omit Translate in the context menu.
    for (const id of ['blank', 'files-row']) {
      fireEvent.contextMenu(row(id));
      expect(screen.queryByRole('menuitem', { name: 'Translate' })).toBeNull();
      fireEvent.pointerDown(document.body);
      await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    }

    // Clicking Translate on another text row returns focus and dispatches translate without a racing clipboard_details_select.
    const detailSelectCallsBefore = calls('clipboard_details_select').length;
    fireEvent.contextMenu(row('second'));
    const translateItem = screen.getByRole('menuitem', { name: 'Translate' });
    expect(translateItem.querySelector('kbd')?.textContent).toBe('⌘T');
    expect(translateItem.getAttribute('aria-description')).toBe('Sends text to the selected translation service.');
    await act(async () => { fireEvent.click(translateItem); });
    expect(screen.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(row('second').querySelector('.history-row-select'));
    expect(calls('clipboard_record_process')).toEqual([['clipboard_record_process', { recordId: 'second', action: 'translate' }]]);
    expect(calls('clipboard_details_select')).toHaveLength(detailSelectCallsBefore);

    // Triggering Translate via a custom shortcut inside the open text menu also works cleanly.
    await act(async () => {
      await bridge.invoke('clipboard_record_shortcut_set', { action: 'translate', binding: { code: 'KeyT', modifiers: ['alt', 'meta'] } });
    });
    fireEvent.contextMenu(row('first'));
    expect(screen.getByRole('menuitem', { name: 'Translate' }).querySelector('kbd')?.textContent).toBe('⌥⌘T');
    await act(async () => { fireEvent.keyDown(document.activeElement!, { key: 't', code: 'KeyT', altKey: true, metaKey: true }); });
    expect(screen.queryByRole('menu')).toBeNull();
    expect(calls('clipboard_record_process').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'translate' });
    expect(calls('clipboard_details_select')).toHaveLength(detailSelectCallsBefore);
  });

  it('keeps text menu Translate clickable when its shortcut is disabled and disables it while processing or on storage error', async () => {
    bridge.snapshot.clipboardControls.shortcuts.translate.enabled = false;
    let finish!: () => void;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_process') return new Promise<void>((resolve) => { finish = resolve; });
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());

    // Disabled shortcut still leaves the Translate menu item clickable with a dash hint.
    fireEvent.contextMenu(row('first'));
    const translateItem = screen.getByRole('menuitem', { name: 'Translate' });
    expect((translateItem as HTMLButtonElement).disabled).toBe(false);
    expect(translateItem.querySelector('kbd')).toBeNull();
    fireEvent.click(translateItem);
    await waitFor(() => expect(calls('clipboard_record_process')).toHaveLength(1));

    // While translation is in flight, opening the menu shows Translate as disabled.
    fireEvent.contextMenu(row('first'));
    expect((screen.getByRole('menuitem', { name: 'Translate' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.pointerDown(document.body);
    await act(async () => { finish(); });

    // Under storageError, Translate in the menu is disabled with a dash hint.
    bridge.snapshot.storageError = 'storage_unavailable';
    await emit('storage_error', 'storage_unavailable');
    fireEvent.contextMenu(row('first'));
    const disabledItem = screen.getByRole('menuitem', { name: 'Translate' });
    expect((disabledItem as HTMLButtonElement).disabled).toBe(true);
    expect(disabledItem.querySelector('kbd')).toBeNull();
  });

  it('opens capability-matched record actions without pasting, with icons and confirmed delete for marked records', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    fireEvent.contextMenu(row('first'), { clientX: 190, clientY: 200 });
    const menu = screen.getByRole('menu');
    const items = within(menu).getAllByRole('menuitem');
    const layout = [...menu.querySelectorAll('[role=menuitem], [role=separator]')].map((item) =>
      item.getAttribute('role') === 'separator' ? '/' : [item.querySelector('.record-menu-label')?.textContent, item.querySelector('kbd')?.textContent]);
    expect(layout).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/',
      ['Translate', '⌘T'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    expect(items.every((item) => item.children.length === 3)).toBe(true);
    expect(items.at(-1)?.classList.contains('clipboard-menu-delete')).toBe(true);
    expect(calls('clipboard_record_use')).toHaveLength(0);
    expect(document.activeElement).toBe(items[0]);
    fireEvent.keyDown(items[0], { key: 'ArrowDown' });
    expect(document.activeElement).toBe(items[1]);
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Tag' }));
    await waitFor(() => expect(records[0].isFavorite).toBe(true));
    expect(screen.queryByRole('menu')).toBeNull();
    fireEvent.contextMenu(row('pinned'));
    expect(screen.queryByRole('menuitem', { name: 'Paste as Plain Text' })).toBeNull();
    const remove = within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Delete' });
    fireEvent.click(remove);
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    expect(row('pinned')).toBeTruthy();
    expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Delete' }));
    fireEvent.keyDown(dialog, { key: 'Enter', code: 'Enter', metaKey: true });
    expect(screen.getByRole('alertdialog', { name: 'Delete This Record?' })).toBe(dialog);
    expect(calls('clipboard_record_update').filter(([, args]) => (args as { action?: string }).action === 'delete')).toHaveLength(0);
    const user = userEvent.setup();
    await user.tab();
    expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Cancel' }));
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(row('pinned')).toBeTruthy();
    fireEvent.contextMenu(row('pinned'));
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Delete' }));
    const reopened = await screen.findByRole('alertdialog');
    expect(document.activeElement).toBe(within(reopened).getByRole('button', { name: 'Delete' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(row('pinned')).toBeNull());
    expect(screen.queryByRole('menu')).toBeNull();
    expect(calls('window_hide')).toHaveLength(0);
  });

  it('pastes by menu record ID and dismisses on outside pointer or scroll', async () => {
    const user = userEvent.setup();
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    fireEvent.contextMenu(row('first'));
    expect(document.activeElement).toBe(screen.getByRole('menuitem', { name: 'Paste' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'paste' }));
    fireEvent.contextMenu(row('first'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Paste as Plain Text' }));
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'pastePlain' }));
    fireEvent.contextMenu(row('first'));
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole('menu')).toBeNull();
    fireEvent.contextMenu(row('first'));
    fireEvent.scroll(document.querySelector('.history-list')!);
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('uses Command-Return polymorphically across text, file, and image rows and menus', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    const key = { key: 'Enter', code: 'Enter', metaKey: true };
    // File row context menu maps Cmd+Return to Paste as Path.
    fireEvent.contextMenu(row('pinned'));
    fireEvent.keyDown(document.activeElement!, { ...key, repeat: true });
    expect(calls('clipboard_record_use')).toHaveLength(0);
    fireEvent.keyDown(document.activeElement!, key);
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'pastePaths' }));
    // Direct Cmd+Return on file row also triggers pastePaths.
    fireEvent.keyDown(row('pinned').querySelector('button')!, key);
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(2));
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'pastePaths' });
    // Text row context menu maps Cmd+Return to Paste as Plain Text.
    fireEvent.contextMenu(row('first'));
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(screen.getByRole('menuitem', { name: 'Delete' }));
    fireEvent.keyDown(document.activeElement!, { ...key, repeat: true });
    expect(calls('clipboard_record_use')).toHaveLength(2);
    fireEvent.keyDown(document.activeElement!, key);
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'pastePlain' }));
    expect(calls('clipboard_record_update')).toHaveLength(0);
  });

  it('ignores the retired image-save shortcut on the row and in its context menu', async () => {
    records[0] = { ...records[0], id: 'picture', kind: 'image' };
    await mount('clipboard');
    await waitFor(() => expect(row('picture')).toBeTruthy());
    const select = row('picture').querySelector<HTMLButtonElement>('.history-row-select')!;
    const shortcut = { key: 's', code: 'KeyS', metaKey: true };
    select.focus();
    fireEvent.keyDown(select, shortcut);
    expect(calls('clipboard_image_save')).toHaveLength(0);
    expect(document.activeElement).toBe(select);

    fireEvent.contextMenu(row('picture'));
    const menu = screen.getByRole('menu');
    expect(within(menu).queryByRole('menuitem', { name: 'Save' })).toBeNull();
    const focused = document.activeElement!;
    fireEvent.keyDown(focused, shortcut);
    expect(screen.getByRole('menu')).toBe(menu);
    expect(document.activeElement).toBe(focused);
    expect(calls('clipboard_image_save')).toHaveLength(0);
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('groups and labels image menu actions and runs the focused item on Return', async () => {
    records[0] = { ...records[0], id: 'picture', kind: 'image' };
    await mount('clipboard');
    await waitFor(() => expect(row('picture')).toBeTruthy());
    const open = () => { fireEvent.contextMenu(row('picture')); return screen.getByRole('menu'); };
    const menu = open();
    expect(menu.style.width).toBe('216px');
    const layout = [...menu.querySelectorAll('[role=menuitem], [role=separator]')].map((item) =>
      item.getAttribute('role') === 'separator' ? '/' : [item.querySelector('.record-menu-label')?.textContent, item.querySelector('kbd')?.textContent]);
    expect(layout).toEqual([
      ['Paste', '↵'], ['Copy', '⌘C'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/',
      ['Delete', '⌘⌫'],
    ]);
    const pinItem = within(menu).getByRole('menuitem', { name: 'Pin' });
    expect([...pinItem.querySelectorAll<HTMLElement>('.record-shortcut-modifiers > span')].map((key) => [key.textContent, key.dataset.single])).toEqual([['⌘', 'true']]);
    const pinKey = pinItem.querySelector<HTMLElement>('.record-shortcut-key')!;
    expect(pinKey.textContent).toBe('P');
    expect(pinKey.classList.contains('history-shortcut-keycap')).toBe(true);
    expect(pinKey.dataset.single).toBe('true');
    fireEvent.scroll(menu);
    expect(screen.getByRole('menu')).toBe(menu);
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp', code: 'ArrowUp' });
    expect(document.activeElement).toBe(within(menu).getByRole('menuitem', { name: 'Delete' }));
    const user = userEvent.setup();
    await user.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}');
    const favorite = within(menu).getByRole('menuitem', { name: 'Tag' });
    expect(document.activeElement).toBe(favorite);
    expect(fireEvent.keyDown(favorite, { key: 'ArrowDown', altKey: true })).toBe(true);
    expect(document.activeElement).toBe(favorite);
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'picture', action: 'bookmark', bookmarkIds: ['bm-1'] }));
    expect(calls('clipboard_record_use')).toHaveLength(0);
    open();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'picture', action: 'paste' }));
  });

  it('reflects customized and disabled shortcuts without stealing a conflicting menu chord', async () => {
    records[0] = { ...records[0], id: 'picture', kind: 'image', isPinned: true, isFavorite: true };
    const shortcuts = bridge.snapshot.clipboardControls.shortcuts;
    shortcuts.pin = { binding: { code: 'KeyU', modifiers: ['meta'] }, enabled: true };
    bridge.snapshot.translationPreferences.shortcuts.openSettings = { code: 'KeyN', modifiers: ['meta'] };
    shortcuts.favorite = { ...shortcuts.favorite, enabled: false };
    bridge.snapshot.capabilities.imageOcr = false;
    await mount('clipboard');
    await waitFor(() => expect(row('picture')).toBeTruthy());
    fireEvent.contextMenu(row('picture'));
    expect(screen.getAllByRole('separator')).toHaveLength(2); // Paste, marks, and Delete remain grouped cleanly.
    const item = (name: string) => screen.getByRole('menuitem', { name });
    expect(item('Tag').querySelector('kbd')).toBeNull();
    expect(item('Unpin').querySelector('kbd')?.textContent).toBe('⌘U');
    expect(item('Note').querySelector('kbd')).toBeNull();
    fireEvent.keyDown(document.activeElement!, { key: 'd', code: 'KeyD', metaKey: true });
    expect(calls('clipboard_record_update')).toHaveLength(0);
    fireEvent.keyDown(document.activeElement!, { key: 'u', code: 'KeyU', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'picture', action: 'pin' }));
  });

  it('updates Paste as Plain Text and its actual key handler while the right-click menu is open', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    fireEvent.contextMenu(row('first'));
    const menu = screen.getByRole('menu');
    const item = within(menu).getByRole('menuitem', { name: 'Paste as Plain Text' });
    const save = async (change: object) => {
      await act(async () => { await bridge.invoke('clipboard_record_shortcut_set', { action: 'pastePlain', ...change }); });
    };
    const key = { key: 'j', code: 'KeyJ', altKey: true };
    await save({ binding: { code: 'KeyJ', modifiers: ['alt'] } });
    expect(item.querySelector('kbd')?.textContent).toBe('⌥J');
    fireEvent.keyDown(document.activeElement!, { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(0);
    await save({ enabled: false });
    expect(item.querySelector('kbd')).toBeNull();
    fireEvent.keyDown(document.activeElement!, key);
    expect(calls('clipboard_record_use')).toHaveLength(0);
    await save({ enabled: true });
    expect(item.querySelector('kbd')?.textContent).toBe('⌥J');
    await save({ binding: null });
    expect(item.querySelector('kbd')).toBeNull();
    await save({ binding: { code: 'KeyJ', modifiers: ['alt'] } });
    expect(screen.getByRole('menu')).toBe(menu);
    fireEvent.keyDown(document.activeElement!, key);
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'pastePlain' }));
  });

  it('routes Command-Return to pastePlain on text, pastePaths on files and local image files, and keeps pure screenshots as a no-op', async () => {
    records = [
      { id: 'text-row', kind: 'text', text: 'Formatted body', date: '2026-11-24T00:00:00Z', isFavorite: false, isPinned: false },
      { id: 'file-row', kind: 'files', text: JSON.stringify(['/tmp/sample.txt']), date: '2026-11-24T00:00:00Z', isFavorite: false, isPinned: false },
      { id: 'local-img-row', kind: 'image', text: 'Local screenshot.png', hasFilePaths: true, date: '2026-11-24T00:00:00Z', isFavorite: false, isPinned: false },
      { id: 'img-row', kind: 'image', text: 'Screenshot', hasFilePaths: false, date: '2026-11-24T00:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('text-row')).toBeTruthy());

    const textSelect = row('text-row').querySelector<HTMLButtonElement>('.history-row-select')!;
    textSelect.focus();
    fireEvent.keyDown(textSelect, { key: 'Enter', code: 'Enter', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'text-row', action: 'pastePlain' }));

    const fileSelect = row('file-row').querySelector<HTMLButtonElement>('.history-row-select')!;
    fileSelect.focus();
    fireEvent.keyDown(fileSelect, { key: 'Enter', code: 'Enter', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'file-row', action: 'pastePaths' }));

    const localImgSelect = row('local-img-row').querySelector<HTMLButtonElement>('.history-row-select')!;
    localImgSelect.focus();
    fireEvent.keyDown(localImgSelect, { key: 'Enter', code: 'Enter', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'local-img-row', action: 'pastePaths' }));

    // Local image context menu shows Paste as Path with ⌘↵ and omits Paste as Image Text; pressing ⌘↵ triggers pastePaths.
    fireEvent.contextMenu(row('local-img-row'));
    const localImgMenu = screen.getByRole('menu');
    expect(within(localImgMenu).queryByRole('menuitem', { name: 'Paste as Image Text' })).toBeNull();
    expect(within(localImgMenu).getByRole('menuitem', { name: 'Paste as Path' }).querySelector('kbd')?.textContent).toBe('⌘↵');
    fireEvent.keyDown(document.activeElement!, { key: 'Enter', code: 'Enter', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(4));
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'local-img-row', action: 'pastePaths' });

    // Pure screenshot image (no file paths): Cmd+Return is a no-op and context menu omits both Paste as Image Text and Paste as Path.
    const countBeforeRaw = calls('clipboard_record_use').length;
    const rawImgSelect = row('img-row').querySelector<HTMLButtonElement>('.history-row-select')!;
    rawImgSelect.focus();
    fireEvent.keyDown(rawImgSelect, { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(countBeforeRaw);
    fireEvent.contextMenu(row('img-row'));
    const rawMenu = screen.getByRole('menu');
    expect(within(rawMenu).queryByRole('menuitem', { name: 'Paste as Image Text' })).toBeNull();
    expect(within(rawMenu).queryByRole('menuitem', { name: 'Paste as Path' })).toBeNull();
  });

  it('allows resuming paused clipboard recording directly from the empty state', async () => {
    records = [];
    bridge.snapshot.clipboardCaptureEnabled = false;
    await mount('clipboard');
    const resume = await screen.findByRole('button', { name: 'Resume Recording' });
    fireEvent.click(resume);
    await waitFor(() => expect(calls('clipboard_capture_set').at(-1)?.[1]).toEqual({ enabled: true }));
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Resume Recording' })).toBeNull());
  });

  it('opens a note card with empty title and full content, saves original text and renders the title', async () => {
    records[0].text = 'Full original content '.repeat(40);
    const user = userEvent.setup();
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    fireEvent.contextMenu(row('first'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const dialog = await screen.findByRole('dialog', { name: 'Note' });
    const title = await within(dialog).findByRole('textbox', { name: 'Title' }) as HTMLInputElement;
    const content = within(dialog).getByRole('textbox', { name: 'Content' }) as HTMLTextAreaElement;
    expect(title.value).toBe(''); expect(content.value).toBe(records[0].text);
    expect(content.readOnly).toBe(false);
    expect(within(dialog).queryByRole('heading')).toBeNull();
    expect(within(dialog).getByText('Content').classList.contains('clipboard-editor-label')).toBe(true);
    expect(document.activeElement).toBe(title);
    await user.type(title, 'A title');
    expect(within(dialog).getByRole('button', { name: 'Cancel' }).textContent).toBe('CancelEsc');
    expect(within(dialog).getByRole('button', { name: 'Save' }).textContent).toBe('Save↵');
    fireEvent.change(content, { target: { value: 'Edited original text' } });
    expect(fireEvent.keyDown(content, { key: 'Enter', shiftKey: true })).toBe(true);
    fireEvent.keyDown(content, { key: 'Enter', isComposing: true });
    fireEvent.keyDown(content, { key: 'Escape', isComposing: true });
    expect(calls('clipboard_record_update')).toHaveLength(0);
    expect(dialog.parentElement?.classList.contains('closing')).toBe(false);
    fireEvent.keyDown(content, { key: 'Enter' });
    await waitFor(() => expect(dialog.parentElement?.classList.contains('closing')).toBe(true));
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'edit', title: 'A title', text: 'Edited original text' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(within(row('first')).getByText('A title')).toBeTruthy();
    fireEvent.mouseEnter(row('first'));
    await waitFor(() => expect(within(row('first')).getByText('Edited original text')).toBeTruthy());
    fireEvent.mouseLeave(row('first'));
    fireEvent.contextMenu(row('first'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    await waitFor(() => expect((screen.getByRole('textbox', { name: 'Title' }) as HTMLInputElement).value).toBe('A title'));
    const reopenedTitle = screen.getByRole('textbox', { name: 'Title' });
    fireEvent.change(reopenedTitle, { target: { value: 'Discard this draft' } });
    fireEvent.keyDown(reopenedTitle, { key: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('window_hide')).toHaveLength(0);
    expect(calls('clipboard_record_update')).toHaveLength(1);
  });

  it.each(['image', 'files'] as const)('omits non-editable Content textarea for %s and saves only title', async (kind) => {
    records = [{ ...records[0], kind, text: kind === 'files' ? '["/synthetic/a.txt"]' : '' }];
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(1));
    fireEvent.contextMenu(row('first')); fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const titleInput = await screen.findByRole('textbox', { name: 'Title' }) as HTMLInputElement;
    expect(screen.queryByRole('textbox', { name: 'Content' })).toBeNull();
    expect(screen.queryByText('Content')).toBeNull();
    expect(screen.queryByText('This content cannot be edited.')).toBeNull();
    expect(screen.queryByRole('heading', { name: 'Note' })).toBeNull();
    expect(screen.getByText('Title').classList.contains('clipboard-editor-label')).toBe(true);
    fireEvent.change(titleInput, { target: { value: 'Media title' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'edit', title: 'Media title' });
    expect(records[0].text).toBe(kind === 'files' ? '["/synthetic/a.txt"]' : '');
  });

  it('retains unsaved edits on failure, traps focus, and cancels without writing', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_update') throw new Error('synthetic failure');
      return original(name, args);
    });
    fireEvent.contextMenu(row('first')); fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const title = await screen.findByRole('textbox', { name: 'Title' });
    fireEvent.change(title, { target: { value: 'Unsaved title' } });
    fireEvent.keyDown(title, { key: 'Tab', shiftKey: true });
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Save' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await screen.findByRole('alert');
    expect((title as HTMLInputElement).value).toBe('Unsaved title');
    expect(records[0].title).toBeUndefined();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update')).toHaveLength(1);
  });

  it('disables menu paste without platform support and retries a failed detail read', async () => {
    bridge.snapshot.capabilities.autoPaste = false;
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    const original = bridge.invoke.getMockImplementation()!;
    let fail = true;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_detail' && fail) throw new Error('synthetic failure');
      return original(name, args);
    });
    fireEvent.contextMenu(row('first'));
    expect((screen.getByRole('menuitem', { name: 'Paste' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    await screen.findByRole('alert');
    expect((screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true);
    fail = false; fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    const content = await screen.findByRole('textbox', { name: 'Content' }) as HTMLTextAreaElement;
    expect(content.value).toBe('Saved text');
  });

  it('renders styled note titles, swaps instantaneously to single-line content on hover without tray/IPC, and restores title on mouse leave', async () => {
    records[0].title = 'A compact note';
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    const record = row('first');
    expect(record.querySelector('.clipboard-record-title')?.textContent).toBe('A compact note');
    expect(record.querySelector('.clipboard-note-title-text')?.textContent).toBe('A compact note');
    expect(record.querySelector('.clipboard-note-badge')).toBeNull();
    expect(record.querySelector('.clipboard-record-tray')).toBeNull();
    expect(record.querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('false');
    expect(record.dataset.noteRevealed).toBe('false');
    expect(calls('clipboard_record_detail')).toHaveLength(0);

    for (let index = 0; index < 2; index++) {
      fireEvent.mouseEnter(record);
      expect(record.dataset.noteRevealed).toBe('true');
      expect(record.querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('true');
      expect(record.querySelector('.clipboard-record-tray')).toBeNull();
      expect(record.querySelector('.clipboard-note-title-text')).toBeNull();
      const noteText = record.querySelector('.clipboard-record-title .clipboard-note-text');
      expect(noteText?.textContent).toBe('Saved text');
      expect(record.querySelector('.clipboard-record-original')).toBeNull();
      fireEvent.mouseLeave(record);
      expect(record.dataset.noteRevealed).toBe('false');
      expect(record.querySelector('.clipboard-note-text')).toBeNull();
      expect(record.querySelector('.clipboard-note-title-text')?.textContent).toBe('A compact note');
    }
    expect(calls('clipboard_record_use')).toHaveLength(0);
    expect(calls('clipboard_record_detail')).toHaveLength(0);
    expect(row('pinned').querySelector('.clipboard-record-body')).toBeNull();
  });

  it('folds long multiline notes into single-line summaries on hover without loading detail IPC or progress bars', async () => {
    records[0].title = 'Long note';
    const longSummary = 'Line of clipboard text\n'.repeat(15).slice(0, 256);
    records[0].text = longSummary;
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));

    fireEvent.mouseEnter(row('first'));
    expect(within(row('first')).queryByRole('progressbar')).toBeNull();
    expect(row('first').querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('true');
    const previewText = row('first').querySelector('.clipboard-note-text')?.textContent ?? '';
    expect(previewText).toBe(formatListTitle(longSummary));
    expect(previewText).not.toContain('\n');
    expect(countUnicodeScalars(previewText)).toBeLessThanOrEqual(256);
    expect(within(row('first')).queryByRole('progressbar')).toBeNull();
    expect(calls('clipboard_record_detail')).toHaveLength(0);
  });

  it('allows inline single-line note reveal whether the Detail pane is syncing, locked, or closed, and triggers on mousemove', async () => {
    records[0].title = 'Synced note';
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.recordsBrowsing = true;
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));

    // Detail syncing: hover reveals inline single-line preview immediately.
    fireEvent.mouseEnter(row('first'));
    expect(row('first').dataset.noteRevealed).toBe('true');
    expect(row('first').querySelector('.clipboard-note-text')?.textContent).toBe('Saved text');
    fireEvent.mouseLeave(row('first'));
    expect(row('first').dataset.noteRevealed).toBe('false');
    expect(row('first').querySelector('.clipboard-note-text')).toBeNull();

    // Detail closed + context menu close while cursor remains inside row: mousemove recovers reveal.
    await windowState({ clipboardDetailVisible: false });
    fireEvent.contextMenu(row('first'), { clientX: 60, clientY: 60 });
    expect(await screen.findByRole('menu', { name: 'Actions' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull());
    fireEvent.mouseMove(row('first'), { clientX: 62, clientY: 62 });
    expect(row('first').dataset.noteRevealed).toBe('true');
    expect(row('first').querySelector('.clipboard-note-text')?.textContent).toBe('Saved text');

    // Detail locked on another record: hover reveals inline preview normally too.
    await windowState({ clipboardDetailVisible: true, recordsBrowsing: false });
    expect(row('first').dataset.noteRevealed).toBe('true');
    fireEvent.mouseLeave(row('first'));
    expect(row('first').dataset.noteRevealed).toBe('false');
    fireEvent.mouseMove(row('first'), { clientX: 64, clientY: 64 });
    expect(row('first').dataset.noteRevealed).toBe('true');
  });

  it('reveals noted text and file rows on keyboard focus without timers, ignores pointer-modality clicks, and keeps search focus on note titles', async () => {
    records = [
      { id: 'note-text', kind: 'text', title: 'Text note', text: 'Keyboard focused body', date: '2026-12-01T10:02:00Z', isFavorite: false, isPinned: false },
      { id: 'note-file', kind: 'files', title: 'File note', text: '["/tmp/spec.md"]', date: '2026-12-01T10:01:00Z', isFavorite: false, isPinned: false },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => (
      name === 'clipboard_files'
        ? Promise.resolve([{ path: '/tmp/spec.md', name: 'spec.md', exists: true, isDir: false, isImage: false, iconDataUrl: null }])
        : original(name, args)
    ));
    const observerSpy = vi.fn();
    const previousObserver = globalThis.ResizeObserver;
    vi.stubGlobal('ResizeObserver', class {
      constructor() { observerSpy(); }
      observe() {}
      disconnect() {}
    });
    try {
      await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(2));
      await waitFor(() => expect(row('note-file').dataset.recordId).toBe('note-file'));

      // Initial state with search box focused: first row is tabbable but not DOM-focused, so note title stays visible.
      const searchBox = screen.getByRole('searchbox');
      expect(document.activeElement).toBe(searchBox);
      expect(row('note-text').dataset.noteRevealed).toBe('false');
      expect(row('note-text').querySelector('.clipboard-note-title-text')?.textContent).toBe('Text note');

      // Moving down from search box steps from the implicit first row to row 2 (file note), revealing single-line filename; ArrowUp returns to row 1 (text note).
      fireEvent.keyDown(searchBox, { key: 'ArrowDown' });
      const btn2 = row('note-file').querySelector<HTMLButtonElement>('.history-row-select')!;
      expect(document.activeElement).toBe(btn2);
      expect(row('note-file').dataset.noteRevealed).toBe('true');
      expect(row('note-file').querySelector('.clipboard-file-name')?.textContent).toBe('spec.md');
      expect(row('note-text').dataset.noteRevealed).toBe('false');

      fireEvent.keyDown(btn2, { key: 'ArrowUp' });
      const btn1 = row('note-text').querySelector<HTMLButtonElement>('.history-row-select')!;
      expect(document.activeElement).toBe(btn1);
      expect(row('note-file').dataset.noteRevealed).toBe('false');
      expect(row('note-file').querySelector('.clipboard-note-title-text')?.textContent).toBe('File note');
      expect(row('note-text').dataset.noteRevealed).toBe('true');
      expect(row('note-text').querySelector('.clipboard-note-text')?.textContent).toBe('Keyboard focused body');

      // Blurring the row restores the note title.
      fireEvent.blur(btn1);
      expect(row('note-text').dataset.noteRevealed).toBe('false');
      expect(row('note-text').querySelector('.clipboard-note-title-text')?.textContent).toBe('Text note');

      // Pointer click sets focusModality=pointer before focus: keeps pointer reveal intact during press (avoiding DOM detachment before mouseup/click), then collapses cleanly on mouseLeave.
      fireEvent.mouseEnter(row('note-text'));
      expect(row('note-text').dataset.noteRevealed).toBe('true');
      fireEvent.pointerDown(btn1, { button: 0 });
      fireEvent.mouseDown(btn1, { button: 0 });
      act(() => btn1.focus());
      expect(row('note-text').dataset.noteRevealed).toBe('true');
      fireEvent.mouseLeave(row('note-text'));
      expect(row('note-text').dataset.noteRevealed).toBe('false');
      expect(row('note-text').querySelector('.clipboard-note-title-text')?.textContent).toBe('Text note');

      // Direct ClipboardNotePreview render uses zero timers and zero ResizeObserver instances.
      observerSpy.mockClear();
      vi.useFakeTimers();
      const standalone = render(<ClipboardNotePreview record={records[0]} revealed={false} native />);
      standalone.rerender(<ClipboardNotePreview record={records[0]} revealed native />);
      expect(standalone.container.querySelector('.clipboard-record-tray')).toBeNull();
      standalone.rerender(<ClipboardNotePreview record={records[0]} revealed={false} native />);
      standalone.unmount();
      expect(vi.getTimerCount()).toBe(0);
      expect(observerSpy).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
      vi.stubGlobal('ResizeObserver', previousObserver);
    }
  });

  it('keeps hovered noted links and files connected across mousedown/focus so click reliably activates paste, and enforces pointer-events: none on row children', async () => {
    records = [
      { id: 'note-link', kind: 'text', textSubtype: 'link', title: 'Docs Link', text: 'https://example.com/very/long/path/to/resource?tab=1', date: '2026-12-01T10:02:00Z', isFavorite: false, isPinned: false },
      { id: 'note-file', kind: 'files', title: 'Release Archive', text: '["/tmp/archive.zip"]', date: '2026-12-01T10:01:00Z', isFavorite: false, isPinned: false },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_files') {
        return Promise.resolve([{ path: '/tmp/archive.zip', name: 'archive.zip', exists: true, isDir: false, isImage: false, iconDataUrl: null }]);
      }
      if (name === 'clipboard_record_use') {
        return Promise.resolve({ code: 'copied', copyStatus: 'current', version: 2 });
      }
      return original(name, args);
    });
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = clipboardCss;
    document.head.appendChild(style);
    try {
      await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(2));

      const linkRow = row('note-link');
      const linkBtn = linkRow.querySelector<HTMLButtonElement>('.history-row-select')!;
      const bodyChild = linkBtn.querySelector<HTMLElement>('.clipboard-record-body')!;
      expect(window.getComputedStyle(bodyChild).pointerEvents).toBe('none');

      // Hover reveals rich link child spans; pressing and pointer-focusing must NOT detach pressedNode or snap back to note title before click.
      fireEvent.mouseEnter(linkRow);
      expect(linkRow.dataset.noteRevealed).toBe('true');
      const pressedNode = linkRow.querySelector<HTMLElement>('.clipboard-link-host')!;
      expect(pressedNode).not.toBeNull();
      expect(pressedNode.textContent).toBe('example.com');

      fireEvent.pointerDown(linkBtn, { button: 0 });
      fireEvent.mouseDown(linkBtn, { button: 0 });
      act(() => linkBtn.focus());
      expect(pressedNode.isConnected).toBe(true);
      expect(linkRow.dataset.noteRevealed).toBe('true');

      fireEvent.mouseUp(linkBtn, { button: 0 });
      fireEvent.click(linkBtn);
      await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(1));
      expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({
        recordId: 'note-link',
        action: 'activate',
      });

      // Clicking another row clears a stale keyboard reveal from the previous row without preserving it on the wrong row.
      fireEvent.mouseLeave(linkRow);
      expect(linkRow.dataset.noteRevealed).toBe('false');
      const searchBox = screen.getByRole('searchbox');
      searchBox.focus();
      delete document.documentElement.dataset.focusModality;
      fireEvent.keyDown(searchBox, { key: 'ArrowDown' });
      const fileRow = row('note-file');
      const fileBtn = fileRow.querySelector<HTMLButtonElement>('.history-row-select')!;
      expect(document.activeElement).toBe(fileBtn);
      expect(fileRow.dataset.noteRevealed).toBe('true');

      fireEvent.pointerDown(linkBtn, { button: 0 });
      document.documentElement.dataset.focusModality = 'pointer';
      fireEvent.mouseDown(linkBtn, { button: 0 });
      act(() => linkBtn.focus());
      expect(fileRow.dataset.noteRevealed).toBe('false');
      expect(linkRow.dataset.noteRevealed).toBe('false');
    } finally {
      delete document.documentElement.dataset.focusModality;
      style.remove();
    }
  });

  it('keeps highlight and note reveal locked to ArrowUp/ArrowDown against stationary WebKit pointer events, and cleanly yields to real pointer motion without focus stickiness', async () => {
    records = [
      { id: 'note-1', kind: 'text', title: 'Note One', text: 'Body One', date: '2026-12-01T10:03:00Z', isFavorite: false, isPinned: false },
      { id: 'note-2', kind: 'text', title: 'Note Two', text: 'Body Two', date: '2026-12-01T10:02:00Z', isFavorite: false, isPinned: false },
      { id: 'note-3', kind: 'text', title: 'Note Three', text: 'Body Three', date: '2026-12-01T10:01:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));

    const r1 = row('note-1');
    const r2 = row('note-2');
    const r3 = row('note-3');

    // 1. Hover Row 1: highlight and note reveal match on Row 1.
    fireEvent.mouseEnter(r1, { clientX: 150, clientY: 110 });
    fireEvent.mouseMove(r1, { clientX: 150, clientY: 110 });
    expect(r1.dataset.recordTarget).toBe('true');
    expect(r1.dataset.noteRevealed).toBe('true');
    expect(r1.querySelector('.clipboard-note-text')?.textContent).toBe('Body One');

    // 2. Press ArrowDown to Row 2: Row 2 highlights & reveals; Row 1 restores title.
    const btn1 = r1.querySelector<HTMLButtonElement>('.history-row-select')!;
    const btn2 = r2.querySelector<HTMLButtonElement>('.history-row-select')!;
    const btn3 = r3.querySelector<HTMLButtonElement>('.history-row-select')!;
    fireEvent.keyDown(btn1.closest('.history-row')!, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(btn2);
    expect(r2.dataset.recordTarget).toBe('true');
    expect(r2.dataset.noteRevealed).toBe('true');
    expect(r2.querySelector('.clipboard-note-text')?.textContent).toBe('Body Two');
    expect(r1.dataset.recordTarget).toBeUndefined();
    expect(r1.dataset.noteRevealed).toBe('false');
    expect(r1.querySelector('.clipboard-note-title-text')?.textContent).toBe('Note One');

    // 3. Stationary synthetic WebKit events at exact same coordinates must NOT hijack reveal or highlight, and mouseLeave on Row 1 must NOT collapse Row 2.
    fireEvent.mouseMove(r1, { clientX: 150, clientY: 110 });
    fireEvent.mouseEnter(r1, { clientX: 150, clientY: 110 });
    fireEvent.mouseEnter(r3, { clientX: 150, clientY: 110 });
    fireEvent.mouseLeave(r1);
    expect(r2.dataset.recordTarget).toBe('true');
    expect(r2.dataset.noteRevealed).toBe('true');
    expect(r2.querySelector('.clipboard-note-text')?.textContent).toBe('Body Two');
    expect(r1.dataset.noteRevealed).toBe('false');
    expect(r3.dataset.noteRevealed).toBe('false');

    // 4. Continue ArrowDown to Row 3 and ArrowUp back to Row 2: highlight & reveal stay synchronized.
    fireEvent.keyDown(btn2, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(btn3);
    expect(r3.dataset.recordTarget).toBe('true');
    expect(r3.dataset.noteRevealed).toBe('true');
    expect(r2.dataset.noteRevealed).toBe('false');

    fireEvent.keyDown(btn3, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(btn2);
    expect(r2.dataset.recordTarget).toBe('true');
    expect(r2.dataset.noteRevealed).toBe('true');
    expect(r3.dataset.noteRevealed).toBe('false');

    // 5. Real pointer motion to new coordinates moves BOTH highlight and reveal cleanly to Row 1, and leaving restores title.
    fireEvent.mouseMove(r1, { clientX: 156, clientY: 112 });
    expect(r1.dataset.recordTarget).toBe('true');
    expect(r1.dataset.noteRevealed).toBe('true');
    expect(r1.querySelector('.clipboard-note-text')?.textContent).toBe('Body One');
    expect(r2.dataset.recordTarget).toBeUndefined();
    expect(r2.dataset.noteRevealed).toBe('false');

    fireEvent.mouseLeave(r1);
    expect(r1.dataset.noteRevealed).toBe('false');
    expect(r1.querySelector('.clipboard-note-title-text')?.textContent).toBe('Note One');
  });

  it('switches adjacent notes instantaneously without restoring the scroll anchor or calling detail IPC', async () => {
    records = [0, 1].map((index) => ({ ...records[0], id: `adjacent-${index}`, title: `Note ${index}`, text: `Complete adjacent text ${index}` }));
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const scroller = document.querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(scroller, { clientHeight: { configurable: true, value: 100 }, scrollHeight: { configurable: true, value: 1000 } });
    const first = row('adjacent-0'), second = row('adjacent-1');
    Object.defineProperties(first, { offsetTop: { configurable: true, value: 100 }, offsetHeight: { configurable: true, value: 40 } });
    Object.defineProperties(second, { offsetTop: { configurable: true, value: 200 }, offsetHeight: { configurable: true, value: 40 } });
    scroller.scrollTop = 120;
    fireEvent.scroll(scroller);
    let top = 120;
    const writes = vi.fn((value: number) => { top = value; });
    Object.defineProperty(scroller, 'scrollTop', { configurable: true, get: () => top, set: writes });
    Object.defineProperty(first, 'offsetTop', { configurable: true, value: 80 });
    for (let index = 0; index < 4; index++) {
      fireEvent.mouseEnter(first);
      expect(first.querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('true');
      expect(second.querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('false');
      fireEvent.mouseLeave(first);
      fireEvent.mouseEnter(second);
      expect(second.querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('true');
      expect(first.querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('false');
      fireEvent.mouseLeave(second);
    }
    expect(writes).not.toHaveBeenCalled();
    expect(calls('clipboard_record_detail')).toHaveLength(0);
  });

  it.each([false, true])('uses full workspace sessions to dismiss drafts and restore defaults when pinned=%s', async (pinned) => {
    bridge.snapshot.window.clipboardPinned = pinned;
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    bridge.snapshot.clipboardControls.keepSearchOnHide = false;
    bridge.snapshot.clipboardControls.keepFilterOnHide = false;
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'Saved' } });
    await waitFor(() => expect(listRows()).toHaveLength(1));
    fireEvent.contextMenu(row('first')); fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const title = await screen.findByRole('textbox', { name: 'Title' });
    fireEvent.change(title, { target: { value: 'Unsaved draft' } });
    await emit('window://visibility', { label: 'translation', visible: false });
    expect(screen.getByRole('dialog')).toBeTruthy();
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('');
    await windowState({ recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(filterTrigger().dataset.filter).toBe('all');
    // A fresh session enters on the first unpinned record instead of restoring an earlier selection.
    expect([...document.querySelectorAll('.history-row.selected')]).toEqual([row('first')]);
    expect(document.activeElement).toBe(row('first').querySelector('.history-row-select'));
    expect(calls('clipboard_record_update')).toHaveLength(0);
    fireEvent.contextMenu(row('first')); fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    expect((await screen.findByRole('textbox', { name: 'Title' }) as HTMLInputElement).value).toBe('');
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    selectFooterFilter('bookmark:bm-1');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await windowState({ recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(filterTrigger().dataset.filter).toBe('all');
    selectFooterFilter('bookmark:bm-1');
    fireEvent.click(filterTrigger());
    expect(document.querySelector('.history-filter-popover')).toBeTruthy();
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    expect(document.querySelector('.history-filter-popover')).toBeNull();
    expect(filterTrigger().dataset.filter).toBe('all');
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(row('pinned')).toBeTruthy());
    fireEvent.contextMenu(row('pinned'));
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    expect(screen.queryByRole('menu')).toBeNull();
    expect(filterTrigger().dataset.filter).toBe('all');
  });

  it('does not restore the editor after hiding during an in-flight save and removes the visibility listener', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    const view = await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    const original = bridge.invoke.getMockImplementation()!;
    let finish: () => void = () => {};
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_update') return new Promise<void>((resolve) => { finish = resolve; });
      return original(name, args);
    });
    fireEvent.contextMenu(row('first')); fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    await screen.findByRole('textbox', { name: 'Title' });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await act(async () => finish());
    await windowState({ recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect([...document.querySelectorAll('.history-row.selected')]).toEqual([row('first')]);
    expect(document.activeElement).toBe(row('first').querySelector('.history-row-select'));
    view.unmount();
    expect(bridge.listeners.get('window://visibility')?.size).toBe(0);
  });

  it('keeps a shared viewport, one full-height scrollbar, pinned rows and total count footer', async () => {
    queryHandler = async () => ({ ...page(), totalRecords: 100002 });
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(screen.getByText('100,002 records').closest('.history-footer')).toBeTruthy();
    const viewport = document.querySelector('.history-viewport')!;
    expect(viewport.contains(row('pinned'))).toBe(true);
    expect(viewport.contains(row('first'))).toBe(true);
    expect(screen.queryByRole('button', { name: 'Load more' })).toBeNull();
    scrollNearEnd();
    const scrollbar = screen.getByRole('scrollbar', { name: 'Scroll records' });
    expect(scrollbar.parentElement).toBe(viewport);
    expect(scrollbar.closest('.history-list, .history-pinned')).toBeNull();
    expect(scrollbar.getAttribute('aria-valuenow')).toBe('400');
    fireEvent.keyDown(scrollbar, { key: 'Home' });
    expect(document.querySelector('.history-list')!.scrollTop).toBe(400);
    fireEvent.keyDown(scrollbar, { key: 'PageUp' });
    expect(document.querySelector('.history-list')!.scrollTop).toBe(400);
    fireEvent.keyDown(scrollbar, { key: 'ArrowUp' });
    expect(document.querySelector('.history-list')!.scrollTop).toBe(360);
    expect(row('pinned').parentElement?.scrollTop).toBe(0);
  });

  it('drags the full viewport scrollbar without moving pinned records and releases its handler', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    scrollNearEnd();
    Object.defineProperty(document.querySelector('.history-list'), 'clientHeight', { configurable: true, value: 400 });
    fireEvent.scroll(document.querySelector('.history-list')!);
    const scrollbar = screen.getByRole('scrollbar');
    const thumb = scrollbar.firstElementChild!;
    fireEvent.pointerDown(thumb, { pointerId: 9, button: 0, clientY: 300 });
    fireEvent.pointerMove(scrollbar, { pointerId: 9, clientY: 270 });
    const element = document.querySelector('.history-list')!;
    expect(element.scrollTop).toBe(62.5);
    expect(document.querySelector('.history-pinned')!.scrollTop).toBe(0);
    fireEvent.lostPointerCapture(scrollbar, { pointerId: 9 });
    fireEvent.pointerMove(scrollbar, { pointerId: 9, clientY: 0 });
    expect(element.scrollTop).toBe(62.5);
  });

  it('hides the scrollbar after inactivity, reveals it on scroll and keeps it visible during drag', async () => {
    const mounted = await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    await act(async () => {});
    vi.useFakeTimers();
    try {
      scrollNearEnd();
      const scrollbar = screen.getByRole('scrollbar');
      expect(scrollbar.classList.contains('visible')).toBe(true);
      act(() => vi.advanceTimersByTime(1000));
      expect(scrollbar.classList.contains('visible')).toBe(false);
      fireEvent.wheel(document.querySelector('.history-list')!);
      fireEvent.scroll(document.querySelector('.history-list')!);
      expect(scrollbar.classList.contains('visible')).toBe(true);
      fireEvent.pointerDown(scrollbar.firstElementChild!, { pointerId: 7, button: 0, clientY: 20 });
      act(() => vi.advanceTimersByTime(1500));
      expect(scrollbar.classList.contains('visible')).toBe(true);
      fireEvent.lostPointerCapture(scrollbar, { pointerId: 7 });
      act(() => vi.advanceTimersByTime(1000));
      expect(scrollbar.classList.contains('visible')).toBe(false);
      fireEvent.focus(scrollbar);
      act(() => vi.advanceTimersByTime(1500));
      expect(scrollbar.classList.contains('visible')).toBe(true);
      fireEvent.blur(scrollbar);
      act(() => vi.advanceTimersByTime(1000));
      expect(scrollbar.classList.contains('visible')).toBe(false);
      fireEvent.wheel(document.querySelector('.history-list')!);
      fireEvent.scroll(document.querySelector('.history-list')!);
      // Removing a focused control queues jsdom's focus repair on a 1000/60 interval.
      // Vitest's next animation frame is at most 16ms and can stop short of that delay.
      fireEvent.focus(scrollbar);
      mounted.unmount();
      act(() => {
        for (let attempt = 0; attempt < 4 && vi.getTimerCount() > 0; attempt += 1) vi.advanceTimersByTime(Math.ceil(1000 / 60));
      });
      expect(vi.getTimerCount()).toBe(0);
    } finally { vi.useRealTimers(); }
  });

  it('keeps paste failures silent across session resets and events without rendering bottom captions', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    let finish!: (value: { status: string; copyStatus: string; code: string }) => void;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_use') return new Promise((resolve) => { finish = resolve; });
      return original(name, args);
    });
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    fireEvent.click(within(row('first')).getByRole('button', { name: 'Clipboard: Saved text' }));
    await windowState({ recordsSession: 1 });
    await act(async () => finish({ status: 'failed', copyStatus: 'not_written', code: 'clipboard_file_missing' }));
    expect(document.querySelector('.record-feedback')).toBeNull();
    await emit('clipboard_use_failed', { status: 'failed', copyStatus: 'not_written', code: 'clipboard_image_missing' });
    expect(document.querySelector('.record-feedback')).toBeNull();
  });

  it('retains appended pages and their scroll position across cached favorite switches', async () => {
    const sample = records[0];
    records = Array.from({ length: 102 }, (_, index) => ({ ...sample, id: `deep-${index}`, text: `Deep text ${index}`, isFavorite: index === 101, bookmarkId: index === 101 ? 'bm-1' : null }));
    queryHandler = async ({ cursor: next, favoritesOnly, bookmarkId }) => {
      if (favoritesOnly || bookmarkId) {
        const only = records.filter((r) => r.bookmarkId === 'bm-1' || r.isFavorite);
        return { records: only, cursor: null, hasMore: false, totalRecords: only.length };
      }
      return { records: next ? records.slice(100) : records.slice(0, 100), cursor: next ? null : cursor, hasMore: !next, totalRecords: records.length };
    };
    await mount('clipboard');
    const list = document.querySelector<HTMLElement>('.history-list')!;
    const items = document.querySelector<HTMLElement>('.history-items')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('100'));
    scrollNearEnd(); await waitFor(() => expect(items.dataset.loadedCount).toBe('102'));
    expect(items.dataset.virtualized).toBe('true');
    expect(listRows().length).toBeLessThan(60);
    Object.defineProperties(list, { clientHeight: { configurable: true, value: 100 }, scrollHeight: { configurable: true, value: 102 * 72 } });
    list.scrollTop = 101 * 72; fireEvent.scroll(list);
    expect(row('deep-101')).toBeTruthy();
    selectFooterFilter('bookmark:bm-1'); await waitFor(() => expect(listRows()).toHaveLength(1));
    selectFooterFilter('all'); expect(items.dataset.loadedCount).toBe('102');
    expect(list.scrollTop).toBe(101 * 72);
    expect(row('deep-101')).toBeTruthy();
  });

  it('updates a saved note immediately without discarding deep pages or the current scroll position', async () => {
    const sample = records[0];
    records = Array.from({ length: 102 }, (_, index) => ({ ...sample, id: `note-${index}`, text: `Deep note ${index}`, isFavorite: index === 101, bookmarkId: index === 101 ? 'bm-1' : null }));
    queryHandler = async ({ cursor: next, favoritesOnly, bookmarkId }) => {
      const onlyBm = Boolean(favoritesOnly || bookmarkId);
      return { records: onlyBm ? records.filter((record) => record.bookmarkId === 'bm-1') : next ? records.slice(100) : records.slice(0, 100), cursor: onlyBm || next ? null : cursor, hasMore: !onlyBm && !next, totalRecords: onlyBm ? 1 : records.length };
    };
    await mount('clipboard');
    const list = document.querySelector<HTMLElement>('.history-list')!;
    const items = document.querySelector<HTMLElement>('.history-items')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('100'));
    scrollNearEnd(); await waitFor(() => expect(items.dataset.loadedCount).toBe('102'));
    Object.defineProperties(list, { clientHeight: { configurable: true, value: 100 }, scrollHeight: { configurable: true, value: 102 * 72 } });
    list.scrollTop = 101 * 72; fireEvent.scroll(list);
    fireEvent.mouseEnter(row('note-101'));
    fireEvent.contextMenu(row('note-101'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    await waitFor(() => expect(screen.getByRole('textbox', { name: 'Content' })).toHaveProperty('value', 'Deep note 101'));
    fireEvent.change(screen.getByRole('textbox', { name: 'Title' }), { target: { value: 'Updated deep title' } });
    fireEvent.change(screen.getByRole('textbox', { name: 'Content' }), { target: { value: 'Updated full note content' } });
    const queried = calls('clipboard_query').length;
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull());
    expect(items.dataset.loadedCount).toBe('102');
    expect(within(row('note-101')).getByText('Updated deep title')).toBeTruthy();
    fireEvent.mouseEnter(row('note-101'));
    await waitFor(() => expect(within(row('note-101')).getByText('Updated full note content')).toBeTruthy());
    expect(calls('clipboard_query')).toHaveLength(queried);
    expect(list.scrollTop).toBe(101 * 72);
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(within(row('note-101')).getByText('Updated deep title')).toBeTruthy());
    selectFooterFilter('all');
    expect(items.dataset.loadedCount).toBe('102');
    expect(list.scrollTop).toBe(101 * 72);
  });

  it('removes an edited record from cached search results and updates the matching count without replacing browsed pages', async () => {
    queryHandler = async ({ query, favoritesOnly, bookmarkId }) => {
      const onlyBm = Boolean(favoritesOnly || bookmarkId);
      const matching = records.filter((record) => (!onlyBm || record.isFavorite) && record.text.toLowerCase().includes(query.toLowerCase()));
      return { records: matching, cursor: null, hasMore: false, totalRecords: matching.length };
    };
    const { result } = renderHook(() => useClipboard(true, 'Saved', null, () => true));
    await waitFor(() => expect(result.current.page.records).toHaveLength(1));
    const queried = calls('clipboard_query').length;
    act(() => result.current.applyEdit('first', { title: 'Different title', text: 'Different original content' }));
    expect(result.current.page.records).toHaveLength(0);
    expect(result.current.page.totalRecords).toBe(0);
    expect(calls('clipboard_query')).toHaveLength(queried);
  });

  it('keeps edited title matches in cached search results and removes them when the title is cleared', async () => {
    records[0].isFavorite = true;
    records[0].bookmarkId = 'bm-1';
    queryHandler = async ({ favoritesOnly, bookmarkId }) => {
      const onlyBm = Boolean(favoritesOnly || bookmarkId);
      const matching = records.filter((record) => (!onlyBm || record.bookmarkId === 'bm-1' || record.isFavorite) && record.text.includes('Saved'));
      return { records: matching, cursor: null, hasMore: false, totalRecords: matching.length };
    };
    const { result, rerender } = renderHook(({ bookmarkId }) => useClipboard(true, 'Saved', bookmarkId, () => true), { initialProps: { bookmarkId: null as string | null } });
    await waitFor(() => expect(result.current.page.records).toHaveLength(1));
    const queried = calls('clipboard_query').length;
    act(() => result.current.applyEdit('first', { title: 'SAVED 海浪', text: 'Different original content' }));
    expect(result.current.page.records).toHaveLength(1);
    expect(result.current.page.totalRecords).toBe(1);
    rerender({ bookmarkId: 'bm-1' });
    await waitFor(() => expect(result.current.page.totalRecords).toBe(1));
    const afterBmQuery = calls('clipboard_query').length;
    act(() => result.current.applyEdit('first', { title: '', text: 'Different original content' }));
    expect(result.current.page.records).toHaveLength(0);
    expect(result.current.page.totalRecords).toBe(0);
    rerender({ bookmarkId: null });
    expect(result.current.page.totalRecords).toBe(0);
    expect(calls('clipboard_query')).toHaveLength(afterBmQuery);
  });

  it('keeps a deep page after a local favorite followed by an uncached filter response with a short alternate page', async () => {
    const sample = records[0];
    records = Array.from({ length: 102 }, (_, index) => ({ ...sample, id: `deep-${index}`, text: `Deep text ${index}` }));
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name !== 'clipboard_query') return original(name, args);
      const request = args as { favoritesOnly: boolean; bookmarkId?: string; kind?: ClipboardKind; cursor: unknown };
      const onlyBm = Boolean(request.favoritesOnly || request.bookmarkId);
      const wire = (rows: ClipboardRecord[], more: boolean) => ({ records: rows.map((record) => ({ ...record, sourceAppId: null })), sources: {}, totalRecords: onlyBm ? records.filter((record) => record.bookmarkId === 'bm-1' || record.isFavorite).length : records.length, hasMore: more, cursor: more ? cursor : null });
      return onlyBm
        ? { page: wire(records.filter((record) => record.bookmarkId === 'bm-1' || record.isFavorite), false), alternate: { ...wire(records.slice(0, 100), true), totalRecords: records.length } }
        : { page: wire(request.cursor ? records.slice(100) : records.slice(0, 100), !request.cursor), alternate: null };
    });
    await mount('clipboard');
    const list = document.querySelector<HTMLElement>('.history-list')!;
    const items = document.querySelector<HTMLElement>('.history-items')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('100'));
    scrollNearEnd(); await waitFor(() => expect(items.dataset.loadedCount).toBe('102'));
    let physicalTop = 400;
    Object.defineProperties(list, {
      scrollHeight: { configurable: true, get: () => Number(items.dataset.loadedCount ?? 0) * 72 },
      scrollTop: { configurable: true, get: () => Math.max(0, Math.min(physicalTop, list.scrollHeight - list.clientHeight)), set: (value: number) => { physicalTop = Math.max(0, Math.min(value, list.scrollHeight - list.clientHeight)); } },
    });
    const deepTop = 101 * 72 - 100;
    list.scrollTop = deepTop; fireEvent.scroll(list);
    clickRowMenu('deep-101', 'Tag');
    await waitFor(() => expect(row('deep-101').querySelector('.history-row-select')?.getAttribute('aria-description')).toBe('Tagged'));
    selectFooterFilter('bookmark:bm-1'); await waitFor(() => expect(listRows()).toHaveLength(1));
    selectFooterFilter('all');
    expect(items.dataset.loadedCount).toBe('102');
    expect(row('deep-101')).toBeTruthy();
    expect(list.scrollTop).toBe(deepTop);
    expect(records[101].isFavorite).toBe(true);
  });

  it('serializes rapid local flag toggles so both cached filters retain the final backend value', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    selectFooterFilter('all');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const list = document.querySelector<HTMLElement>('.history-list')!;
    list.scrollTop = 60; fireEvent.scroll(list);
    const firstSelect = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    act(() => firstSelect.focus());
    fireEvent.keyDown(firstSelect, { key: 'd', code: 'KeyD', metaKey: true });
    fireEvent.keyDown(firstSelect, { key: 'd', code: 'KeyD', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_update')).toHaveLength(2));
    await waitFor(() => expect(firstSelect.getAttribute('aria-description')).toBeNull());
    expect(records[0].isFavorite).toBe(false);
    selectFooterFilter('bookmark:bm-1');
    expect(listRows()).toHaveLength(1);
    expect(row('first')?.hidden).toBe(true);
  });

  it('updates a deep local favorite without discarding browsed pages or fetching the first page', async () => {
    const sample = records[0];
    records = Array.from({ length: 102 }, (_, index) => ({ ...sample, id: `deep-${index}`, text: `Deep text ${index}` }));
    queryHandler = async ({ cursor: next }) => ({ records: next ? records.slice(100) : records.slice(0, 100), cursor: next ? null : cursor, hasMore: !next, totalRecords: records.length });
    await mount('clipboard');
    const list = document.querySelector<HTMLElement>('.history-list')!;
    const items = document.querySelector<HTMLElement>('.history-items')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('100'));
    scrollNearEnd(); await waitFor(() => expect(items.dataset.loadedCount).toBe('102'));
    Object.defineProperties(list, { clientHeight: { configurable: true, value: 100 }, scrollHeight: { configurable: true, value: 102 * 72 } });
    list.scrollTop = 101 * 72; fireEvent.scroll(list);
    const before = calls('clipboard_query').length;
    clickRowMenu('deep-101', 'Tag');
    await waitFor(() => expect(row('deep-101').querySelector('.history-row-select')?.getAttribute('aria-description')).toBe('Tagged'));
    expect(items.dataset.loadedCount).toBe('102');
    expect(calls('clipboard_query')).toHaveLength(before);
    expect(list.scrollTop).toBe(101 * 72);
  });

  it('defers external clipboard refresh while browsing and refreshes on return to the top', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    const list = document.querySelector<HTMLElement>('.history-list')!;
    list.scrollTop = 80; fireEvent.scroll(list);
    const before = calls('clipboard_query').length;
    records.unshift({ ...records[0], id: 'new', text: 'New external text' });
    await emit('clipboard_changed', 1);
    expect(calls('clipboard_query')).toHaveLength(before);
    expect(row('first')).toBeTruthy();
    expect(row('new')).toBeNull();
    list.scrollTop = 0; fireEvent.scroll(list);
    await waitFor(() => expect(calls('clipboard_query').length).toBe(before + 1));
    await waitFor(() => expect(row('new')).toBeTruthy());
    expect(list.scrollTop).toBe(0);
  });

  it('refreshes a deep scrolled list immediately on an immediate clipboard_changed event while preserving loaded pages', async () => {
    const deep = Array.from({ length: 130 }, (_, index) => ({
      ...records[0],
      id: `deep-${index}`,
      text: `Deep item ${index}`,
      date: `2026-11-${String(1 + (index % 28)).padStart(2, '0')}T00:00:00Z`,
      isPinned: false,
    }));
    records = deep;
    queryHandler = async (request) => {
      const start = (request.cursor as { sequence?: number } | null)?.sequence ?? 0;
      const ordered = [...records.filter((r) => r.isPinned), ...records.filter((r) => !r.isPinned)];
      const slice = ordered.slice(start, start + 100);
      const next = start + slice.length;
      return {
        records: slice,
        cursor: next < ordered.length ? { pinned: false, createdAt: next, sequence: next } : null,
        hasMore: next < ordered.length,
        totalRecords: ordered.length,
      };
    };
    const hook = renderHook(() => useClipboard(true, '', null, () => true));
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(100));
    await act(async () => { await hook.result.current.loadMore(); });
    expect(hook.result.current.page.records).toHaveLength(130);

    // Simulate an external pin from the detail pane while scrolled deep on page 2.
    deep[105].isPinned = true;
    await emit('clipboard_changed', { revision: 42, immediate: true });
    await waitFor(() => expect(hook.result.current.page.records[0]?.id).toBe('deep-105'));
    expect(hook.result.current.page.records[0]?.isPinned).toBe(true);
    expect(hook.result.current.page.records).toHaveLength(130);
  });

  it('pastes the top nine results sequentially from pinned items downward using Command digits in each group', async () => {
    records.splice(0, 0, records.pop()!);
    for (let index = 2; index <= 10; index++) records.push({ ...records[1], id: `item-${index}`, kind: index % 2 === 0 ? 'image' : 'text', isFavorite: index === 4, bookmarkId: index === 4 ? 'bm-1' : null });
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(11));
    const search = screen.getByRole('searchbox');
    const digit = (number: number, extra = {}) => fireEvent.keyDown(search, { key: String(number), code: `Digit${number}`, metaKey: true, ...extra });
    await act(async () => { for (let index = 1; index <= 9; index++) digit(index); });
    const expectedIds = ['pinned', 'first', 'item-2', 'item-3', 'item-4', 'item-5', 'item-6', 'item-7', 'item-8'];
    for (let index = 1; index <= 9; index++) {
      expect(calls('clipboard_record_use')[index - 1]?.[1]).toEqual({ recordId: expectedIds[index - 1], action: 'paste' });
    }
    digit(1, { repeat: true }); digit(1, { isComposing: true }); digit(1, { shiftKey: true }); digit(0);
    expect(calls('clipboard_record_use')).toHaveLength(9);
    selectFooterFilter('image');
    await waitFor(() => expect(listRows()).toHaveLength(5));
    await act(async () => { digit(2); digit(6); });
    expect(calls('clipboard_record_use').slice(9).map(([, args]) => args)).toEqual([{ recordId: 'item-2', action: 'paste' }]);
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    await act(async () => { digit(1); digit(2); digit(3); });
    expect(calls('clipboard_record_use').slice(10).map(([, args]) => args)).toEqual([
      { recordId: 'pinned', action: 'paste' },
      { recordId: 'item-4', action: 'paste' },
    ]);
  });

  it('refreshes an active query after search preferences change and never pastes a stale numbered result', async () => {
    const initial = records[0];
    const ocr = { ...initial, id: 'ocr', kind: 'image' as const, text: '', imageTextMatch: true };
    let respond: (() => void) | undefined;
    queryHandler = async ({ query }) => {
      if (query === 'Saved' && bridge.snapshot.clipboardControls.search?.imageText && !bridge.snapshot.clipboardControls.search.body) {
        return new Promise((resolve) => { respond = () => { resolve({ ...page(), records: [ocr], totalRecords: 1 }); }; });
      }
      return page(query);
    };
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole('searchbox');
    fireEvent.change(search, { target: { value: 'Saved' } });
    await waitFor(() => expect(listRows()).toHaveLength(1));
    const controls = bridge.snapshot.clipboardControls;
    controls.search = { mode: 'exact', body: false, note: false, imageText: true };
    await emit('clipboard_controls_changed', controls);
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(0);
    expect(listRows()).toHaveLength(0);
    await waitFor(() => expect(respond).toBeDefined());
    await act(async () => respond!());
    expect(row('ocr')).toBeTruthy();
    expect(within(row('ocr')).queryByText('Matched image text')).toBeNull();
    expect(row('ocr').querySelector('.clipboard-search-match')).toBeNull();
    expect(within(row('ocr')).getByRole('button', { name: /^Clipboard:/ }).getAttribute('aria-description')).toBeNull();
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'ocr', action: 'paste' }));
  });

  it('reports invalid regex without displaying stale rows or a generic retry', async () => {
    bridge.snapshot.clipboardControls.search = { mode: 'regex', body: true, note: true, imageText: true };
    queryHandler = async ({ query }) => { if (query === '[') throw 'clipboard_invalid_regex'; return page(query); };
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole('searchbox');
    fireEvent.change(search, { target: { value: '[' } });
    expect((await screen.findByRole('alert')).textContent).toContain('regular expression is invalid');
    expect(listRows()).toHaveLength(0);
    expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
    fireEvent.change(search, { target: { value: 'Saved' } });
    await waitFor(() => expect(listRows()).toHaveLength(1));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('shows the actual quick-paste slots while Command is held and clears them on release or blur', async () => {
    records.push({ ...records[0], id: 'image', kind: 'image' });
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));
    const search = screen.getByRole('searchbox');
    const hint = (id: string) => row(id).querySelector('.clipboard-quick-paste-hint')?.textContent;
    const hold = () => fireEvent.keyDown(search, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(hint('first')).toBeUndefined();
    hold();
    expect(hint('pinned')).toBe('1');
    expect(hint('first')).toBe('2');
    expect(hint('image')).toBe('3');
    selectFooterFilter('image');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    expect(hint('image')).toBeUndefined();
    hold();
    expect(hint('image')).toBe('1');
    expect(hint('first')).toBeUndefined();
    expect(hint('pinned')).toBeUndefined();
    fireEvent.keyUp(search, { key: '1', code: 'Digit1', metaKey: true });
    expect(hint('image')).toBe('1');
    fireEvent.keyUp(search, { key: 'Meta', code: 'MetaLeft' });
    expect(hint('image')).toBeUndefined();
    hold();
    expect(hint('image')).toBe('1');
    fireEvent.blur(window);
    expect(hint('image')).toBeUndefined();
  });

  it('keeps search, pin, and shortcut chrome icons unchanged while Command is held, leaving only row number badges', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const pin = () => screen.getByRole('button', { name: 'Pin window' });
    const keys = () => screen.getByRole('button', { name: 'Shortcuts' });
    const searchIcon = () => document.querySelector('.history-search > .history-symbol, .history-search > .history-command-hint');
    const search = screen.getByRole('searchbox');
    expect(pin().querySelector('.history-symbol')?.getAttribute('data-symbol')).toBe('pin');
    expect(searchIcon()?.getAttribute('data-symbol')).toBe('magnifyingglass');
    expect(keys().querySelector('.history-symbol')?.getAttribute('data-symbol')).toBe('keyboard');
    expect(screen.getByRole('button', { name: 'Expand preview' }).querySelector('.history-symbol')).toBeTruthy();
    const hold = (extra: Record<string, boolean> = {}) => fireEvent.keyDown(search, { key: 'Meta', code: 'MetaLeft', metaKey: true, ...extra });
    hold();
    expect(document.querySelector('.history-command-hint')).toBeNull();
    expect(pin().querySelector('.history-symbol')?.getAttribute('data-symbol')).toBe('pin');
    expect(searchIcon()?.getAttribute('data-symbol')).toBe('magnifyingglass');
    expect(keys().querySelector('.history-symbol')?.getAttribute('data-symbol')).toBe('keyboard');
    expect(screen.getByRole('button', { name: 'Expand preview' }).querySelector('.history-symbol')?.getAttribute('data-symbol')).toBe('chevron.right');
    expect(row('pinned').querySelector('.clipboard-quick-paste-hint')?.textContent).toBe('1');
    expect(row('first').querySelector('.clipboard-quick-paste-hint')?.textContent).toBe('2');
    fireEvent.keyUp(search, { key: 'Meta', code: 'MetaLeft' });
    expect(row('pinned').querySelector('.clipboard-quick-paste-hint')).toBeNull();
    hold();
    fireEvent.blur(window);
    expect(row('pinned').querySelector('.clipboard-quick-paste-hint')).toBeNull();
  });

  it('retains chrome icons even across remapped or disabled window shortcuts while Command is held', async () => {
    const preferences = bridge.snapshot.translationPreferences;
    preferences.shortcuts.focusSearch = { code: 'KeyJ', modifiers: ['meta'] };
    preferences.shortcuts.pin = { code: 'KeyP', modifiers: ['alt', 'meta'] };
    preferences.disabledShortcuts = ['showShortcuts'];
    bridge.snapshot.clipboardControls.shortcuts.favorite.binding = { code: 'KeyJ', modifiers: ['meta'] };
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    fireEvent.keyDown(screen.getByRole('searchbox'), { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(document.querySelector('.history-search > .history-symbol')?.getAttribute('data-symbol')).toBe('magnifyingglass');
    expect(screen.getByRole('button', { name: 'Pin window' }).querySelector('.history-symbol')?.getAttribute('data-symbol')).toBe('pin');
    expect(screen.getByRole('button', { name: 'Shortcuts' }).querySelector('.history-symbol')?.getAttribute('data-symbol')).toBe('keyboard');
    expect(document.querySelector('.history-command-hint')).toBeNull();
    preferences.shortcuts.focusSearch = { code: 'KeyJ', modifiers: ['meta'] };
    bridge.snapshot.clipboardControls.shortcuts.favorite.binding = { code: 'KeyD', modifiers: ['meta'] };
    await emit('clipboard_controls_changed', bridge.snapshot.clipboardControls);
    await emit('translation_preferences_changed', preferences);
    expect(document.querySelector('.history-command-hint')).toBeNull();
    expect(document.querySelector('.history-search > .history-symbol')?.getAttribute('data-symbol')).toBe('magnifyingglass');
  });

  it('replaces row icons with centered 18px Command badges and overlays top-left on iconless image or expanded note rows', async () => {
    const style = document.createElement('style');
    const css = readFileSync('src/clipboard/clipboard.css', 'utf8') as string;
    const hintRules = css
      .split('\n')
      .filter((line) => (
        line.startsWith('.clipboard-quick-paste-hint ')
        || line.startsWith('.history-row[data-quick-hint')
      ));
    const replaceRule = hintRules.find((line) => line.startsWith('.clipboard-quick-paste-hint '))!;
    const overlayRule = hintRules.find((line) => line.startsWith('.history-row[data-quick-hint=overlay]'))!;
    expect(hintRules.length).toBeGreaterThanOrEqual(3);
    expect(replaceRule).not.toContain('box-shadow:');
    expect(overlayRule).toContain('box-shadow:');
    style.textContent = hintRules.join('\n');
    document.head.append(style);
    records = [
      { id: 'first', date: '2026-11-16T00:00:05Z', kind: 'text', text: 'First text', title: '', isFavorite: false, isPinned: false },
      { id: 'image-row', date: '2026-11-16T00:00:04Z', kind: 'image', text: '', title: '', isFavorite: false, isPinned: false },
      { id: 'img-file', date: '2026-11-16T00:00:03Z', kind: 'files', text: '["/Users/demo/Pictures/photo.png"]', title: '', isFavorite: false, isPinned: false },
      { id: 'note-text', date: '2026-11-16T00:00:02Z', kind: 'text', text: 'Expanded body line 1\nExpanded body line 2', title: 'Text note', isFavorite: false, isPinned: false },
      { id: 'note-image', date: '2026-11-16T00:00:01Z', kind: 'image', text: '', title: 'Image note', isFavorite: false, isPinned: false },
      { id: 'pinned', date: '2026-11-15T00:00:02Z', kind: 'files', text: '["/tmp/missing.txt"]', title: '', isFavorite: true, isPinned: true },
      { id: 'pinned-note-file', date: '2026-11-15T00:00:01Z', kind: 'files', text: '["/tmp/kept.txt"]', title: 'File note', isFavorite: false, isPinned: true },
    ];
    const filesById: Record<string, { path: string; name: string; exists: boolean; isDir: boolean; isImage: boolean; iconDataUrl: null }[]> = {
      pinned: [{ path: '/tmp/missing.txt', name: 'missing.txt', exists: false, isDir: false, isImage: false, iconDataUrl: null }],
      'img-file': [{ path: '/Users/demo/Pictures/photo.png', name: 'photo.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }],
      'pinned-note-file': [{ path: '/tmp/kept.txt', name: 'kept.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }],
    };
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => (
      name === 'clipboard_files'
        ? Promise.resolve(filesById[(args as { recordId: string }).recordId] ?? filesById['pinned-note-file'])
        : original(name, args)
    ));
    const badge = (id: string) => row(id).querySelector<HTMLElement>('.clipboard-quick-paste-hint');
    const opacityOf = (element: Element) => getComputedStyle(element).opacity;
    try {
      await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(7));
      await waitFor(() => expect(row('pinned').querySelector('.clipboard-file[data-missing="true"]')).toBeTruthy());
      await waitFor(() => expect(row('img-file').querySelector('.clipboard-file-thumb')).toBeTruthy());
      expect(row('first').querySelector('.history-row-actions')).toBeNull();
      expect(row('first').querySelector('.history-row-heading')).toBeNull();
      expect(badge('first')).toBeNull();
      expect(row('first').dataset.quickHint).toBeUndefined();
      const firstIconBefore = row('first').querySelector<HTMLElement>('.clipboard-row-icon')!;
      const missingFileIconBefore = row('pinned').querySelector<HTMLElement>('.clipboard-row-icon')!;
      const imageFileThumbBefore = row('img-file').querySelector<HTMLElement>('.clipboard-file-thumb')!;
      expect(opacityOf(missingFileIconBefore)).not.toBe('0');

      fireEvent.keyDown(window, { key: 'Meta', code: 'MetaLeft', metaKey: true });

      // Text row: flat 18x18 centered replacement with underlying icon kept mounted at opacity 0.
      const firstBadge = badge('first')!;
      expect(firstBadge.textContent).toBe('3');
      expect(firstBadge.getAttribute('aria-hidden')).toBe('true');
      expect(row('first').dataset.quickHint).toBe('replace');
      const firstStyle = getComputedStyle(firstBadge);
      expect(firstStyle.position).toBe('absolute');
      expect(firstStyle.left).toBe('8px');
      expect(firstStyle.top).toBe('50%');
      expect(firstStyle.transform).toBe('translateY(-50%)');
      expect(firstStyle.width).toBe('18px');
      expect(firstStyle.height).toBe('18px');
      expect(firstStyle.pointerEvents).toBe('none');
      expect(firstStyle.boxShadow).toMatch(/none/i);
      expect(row('first').querySelector('.clipboard-row-icon')).toBe(firstIconBefore);
      expect(opacityOf(firstIconBefore)).toBe('0');

      // Missing file & single-image file rows: icon stack / thumb kept mounted and fully hidden.
      expect(row('pinned').dataset.quickHint).toBe('replace');
      expect(badge('pinned')?.textContent).toBe('1');
      expect(opacityOf(missingFileIconBefore)).toBe('0');
      expect(badge('pinned-note-file')?.textContent).toBe('2');
      expect(row('img-file').dataset.quickHint).toBe('replace');
      expect(badge('img-file')?.textContent).toBe('5');
      expect(opacityOf(imageFileThumbBefore)).toBe('0');

      // Pure image row: top-left overlay aligned on the same x-axis; image stays visible.
      const imageBadge = badge('image-row')!;
      expect(imageBadge.textContent).toBe('4');
      expect(row('image-row').dataset.quickHint).toBe('overlay');
      const imageBadgeStyle = getComputedStyle(imageBadge);
      expect(imageBadgeStyle.left).toBe('8px');
      expect(imageBadgeStyle.top).toBe('6px');
      expect(imageBadgeStyle.transform).toBe('none');
      const pureImage = row('image-row').querySelector<HTMLImageElement>('.clipboard-image-preview img')!;
      expect(opacityOf(pureImage)).not.toBe('0');

      // Noted rows: top-left leading icon stays stationary when revealed in-place; noted images stay collapsed in the list.
      expect(row('note-text').dataset.quickHint).toBe('replace');
      expect(row('note-image').dataset.quickHint).toBe('replace');
      expect(row('pinned-note-file').dataset.quickHint).toBe('replace');
      expect(opacityOf(row('note-text').querySelector('.clipboard-row-icon')!)).toBe('0');

      fireEvent.mouseEnter(row('note-text'));
      expect(row('note-text').dataset.noteRevealed).toBe('true');
      expect(row('note-text').dataset.quickHint).toBe('replace');
      expect(getComputedStyle(badge('note-text')!).top).toBe('50%');

      fireEvent.mouseEnter(row('note-image'));
      expect(row('note-image').dataset.noteRevealed).toBe('false');
      expect(row('note-image').dataset.quickHint).toBe('replace');
      expect(getComputedStyle(badge('note-image')!).top).toBe('50%');

      fireEvent.mouseEnter(row('pinned-note-file'));
      expect(row('pinned-note-file').dataset.noteRevealed).toBe('true');
      expect(row('pinned-note-file').dataset.quickHint).toBe('replace');

      fireEvent.keyUp(window, { key: 'Meta', code: 'MetaLeft', metaKey: false });
      expect(badge('first')).toBeNull();
      expect(row('first').dataset.quickHint).toBeUndefined();
      expect(row('first').querySelector('.clipboard-row-icon')).toBe(firstIconBefore);
      expect(opacityOf(firstIconBefore)).not.toBe('0');
      expect(opacityOf(missingFileIconBefore)).not.toBe('0');
    } finally { style.remove(); }
  });

  it('assigns 1..9 sequentially from pinned items across unfiltered and filtered lists and ignores legacy letter paste', async () => {
    records.push({ ...records[0], id: 'second', text: 'Second text' });
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));
    const search = screen.getByRole('searchbox');
    const hint = (id: string) => row(id).querySelector('.clipboard-quick-paste-hint')?.textContent;
    // aria-keyshortcuts stays exposed to assistive technology even before holding Command,
    // while visual badges appear only while Command is pressed.
    expect(hint('pinned')).toBeUndefined();
    expect(hint('first')).toBeUndefined();
    expect(row('pinned').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBe('Meta+1');
    expect(row('first').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBe('Meta+2');
    expect(row('second').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBe('Meta+3');
    fireEvent.keyDown(search, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(hint('pinned')).toBe('1');
    expect(hint('first')).toBe('2');
    expect(hint('second')).toBe('3');
    expect(row('pinned').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBe('Meta+1');
    const press = (code: string, extra = {}) => fireEvent.keyDown(search, { key: code.slice(3).toLowerCase(), code, metaKey: true, ...extra });
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true });
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'paste' });
    fireEvent.keyDown(search, { key: '2', code: 'Digit2', metaKey: true });
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'paste' });
    press('KeyB');
    press('KeyB', { repeat: true });
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true, repeat: true });
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true, isComposing: true });
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true, shiftKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(2);
    clickRowMenu('pinned', 'Delete');
    await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(2);
    fireEvent.keyDown(document.body, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    fireEvent.change(search, { target: { value: 'Second' } });
    await waitFor(() => expect(listRows()).toHaveLength(1));
    expect(row('pinned').hidden).toBe(true);
    fireEvent.keyDown(search, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(hint('second')).toBe('1');
    expect(row('second').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBe('Meta+1');
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true });
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'second', action: 'paste' });
    press('KeyB');
    expect(calls('clipboard_record_use')).toHaveLength(3);
  });

  it('keeps clipboard list rows free of row headers without exposing source or date filters', async () => {
    records[0].sourceApp = { name: 'Synthetic Browser' };
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(screen.queryByRole('button', { name: 'Clipboard Filters' })).toBeNull();
    expect(row('first').querySelector('.history-row-heading')).toBeNull();
    expect(row('first').querySelector('time')).toBeNull();
    expect(row('first').querySelector('.history-origin')).toBeNull();
    expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: '', favoritesOnly: false, cursor: null });
  });

  it('starts with a highlighted keyboard target, triggers preview on empty-search Space, and runs record actions from search without a click', async () => {
    bridge.snapshot.window.clipboardDetailVisible = false;
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'search';
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole<HTMLInputElement>('searchbox');
    expect(document.activeElement).toBe(search);
    expect(row('first').getAttribute('data-keyboard-current')).not.toBeNull();
    expect(row('first').getAttribute('data-record-target')).toBe('true');
    fireEvent.mouseMove(row('pinned'));
    fireEvent.keyDown(search, { key: 'Enter', code: 'Enter' });
    // Empty search box forbids typing Space and toggles Preview for the current record, while IME / Ctrl+Space pass through.
    expect(fireEvent.keyDown(search, { key: ' ', code: 'Space', isComposing: true })).toBe(true);
    expect(fireEvent.keyDown(search, { key: ' ', code: 'Space', ctrlKey: true })).toBe(true);
    expect(calls('records_details_toggle')).toHaveLength(0);
    expect(fireEvent.keyDown(search, { key: ' ', code: 'Space', shiftKey: true })).toBe(false);
    expect(calls('records_details_toggle')).toHaveLength(0);
    expect(fireEvent.keyDown(search, { key: ' ', code: 'Space' })).toBe(false);
    expect(calls('records_details_toggle')).toHaveLength(1);
    expect(calls('records_details_toggle')[0][1]).toEqual({ recordId: 'pinned' });
    fireEvent.mouseMove(row('pinned'));
    fireEvent.keyDown(search, { key: 'c', code: 'KeyC', metaKey: true });
    fireEvent.keyDown(search, { key: 'Enter', code: 'Enter', shiftKey: true });
    fireEvent.keyDown(search, { key: 'd', code: 'KeyD', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'bookmark', bookmarkIds: [] }));
    fireEvent.keyDown(search, { key: 'p', code: 'KeyP', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'pin' }));
    expect(calls('records_details_toggle')).toHaveLength(1);
    expect(calls('clipboard_record_use').map(([, args]) => args)).toEqual([{ recordId: 'pinned', action: 'activate' }]);
    expect(document.activeElement).toBe(search);
  });

  it('preserves text editing in non-empty search and blocks commands against a previous query while new results load', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole<HTMLInputElement>('searchbox');
    let complete: (value: ClipboardPage) => void = () => {};
    queryHandler = () => new Promise(resolve => { complete = resolve; });
    const enter = () => fireEvent.keyDown(search, { key: 'Enter', code: 'Enter' });
    // Empty search forbids typing Space; non-empty search allows Space for multi-word queries.
    expect(fireEvent.keyDown(search, { key: ' ', code: 'Space' })).toBe(false);
    fireEvent.change(search, { target: { value: 'synthetic' } });
    expect(fireEvent.keyDown(search, { key: ' ', code: 'Space' })).toBe(true);
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ query: 'synthetic' }));
    enter();
    expect(calls('clipboard_record_use')).toHaveLength(0);
    await act(async () => complete(page('synthetic')));
    await waitFor(() => expect(row('pinned').getAttribute('data-keyboard-current')).not.toBeNull());
    search.setSelectionRange(0, 4);
    expect(fireEvent.keyDown(search, { key: 'c', code: 'KeyC', metaKey: true })).toBe(true);
    expect(fireEvent.keyDown(search, { key: 'Backspace', code: 'Backspace', altKey: true })).toBe(true);
    fireEvent.keyDown(search, { key: 'Enter', code: 'Enter', isComposing: true });
    fireEvent.keyDown(search, { key: 'Enter', code: 'Enter', repeat: true });
    expect(calls('clipboard_record_use')).toHaveLength(0);
    expect(calls('clipboard_record_update')).toHaveLength(0);
    enter();
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'activate' });
  });

  it('copies the active record with Command-C when no text is selected and preserves native search selection copy', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole('searchbox') as HTMLInputElement;
    // Selected search text keeps native copy untouched (both keydown and macOS DOM copy event).
    fireEvent.change(search, { target: { value: 'hello' } });
    search.focus();
    search.setSelectionRange(0, 3);
    expect(fireEvent.keyDown(search, { key: 'c', code: 'KeyC', metaKey: true })).toBe(true);
    expect(fireEvent.copy(search)).toBe(true);
    expect(calls('clipboard_record_copy')).toHaveLength(0);
    // Empty selection copies the active record without hiding the window.
    fireEvent.change(search, { target: { value: '' } });
    await waitFor(() => expect(listRows()).toHaveLength(2));
    search.setSelectionRange(0, 0);
    expect(fireEvent.keyDown(search, { key: 'c', code: 'KeyC', metaKey: true })).toBe(false);
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(1));
    expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });
    expect(fireEvent.keyDown(search, { key: 'Enter', code: 'Enter', shiftKey: true })).toBe(true);
    expect(calls('clipboard_record_use')).toHaveLength(0);
    expect(fireEvent.keyDown(row('first').querySelector('.history-row-select')!, { key: 'c', code: 'KeyC', metaKey: true })).toBe(false);
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(2));
    expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });
    expect(calls('window_hide')).toHaveLength(0);
    fireEvent.contextMenu(row('first'));
    const menu = within(screen.getByRole('menu'));
    expect(menu.getByRole('menuitem', { name: 'Copy' })).toBeTruthy();
    expect(menu.queryByRole('menuitem', { name: 'Copy as Plain Text' })).toBeNull();
    fireEvent.click(menu.getByRole('menuitem', { name: 'Copy' }));
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(3));
    expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('deletes a searched record with Command-Delete without editing the query', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole('searchbox');
    const remove = (node: Element) => fireEvent.keyDown(node, { key: 'Backspace', code: 'Backspace', metaKey: true });
    fireEvent.change(search, { target: { value: 'Saved' } });
    await waitFor(() => expect(row('first').hasAttribute('data-keyboard-current')).toBe(true));
    expect(fireEvent.keyDown(search, { key: 'Backspace', code: 'Backspace', altKey: true })).toBe(true);
    remove(search);
    await waitFor(() => expect(row('first')).toBeNull());
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'delete' });
    expect((search as HTMLInputElement).value).toBe('Saved');
  });

  it.each(['Backspace', 'Enter'])('deletes with a custom %s binding, ignores repeat and keeps search focus', async (code) => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole('searchbox');
    {
      const { shortcuts } = bridge.snapshot.clipboardControls;
      await emit('clipboard_controls_changed', { shortcuts: { ...shortcuts, delete: { ...shortcuts.delete, binding: { code, modifiers: ['alt'] } } } });
    }
    const remove = (target: Element, repeat = false) => fireEvent.keyDown(target, { key: code, code, altKey: true, repeat });
    act(() => search.focus());
    fireEvent.mouseMove(row('pinned'));
    remove(search, true);
    expect(calls('clipboard_record_update')).toHaveLength(0);
    remove(search);
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    expect(calls('clipboard_record_update')).toHaveLength(0);
    expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Delete' }));
    const user = userEvent.setup();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(row('pinned')).toBeNull());
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'delete' });
    expect(document.activeElement).toBe(search);
  });

  it.each([
    ['pinned', { isPinned: true, isFavorite: false, bookmarkId: null }, 'This record is pinned and cannot be recovered once deleted.'],
    ['both', { isPinned: true, isFavorite: true, bookmarkId: 'bm-1' }, 'This record is pinned and tagged, and cannot be recovered once deleted.'],
  ] as const)('asks before deleting a %s record and accepts Esc or Enter', async (id, marks, text) => {
    records = [{ ...records[0], id, ...marks }];
    await mount('clipboard');
    await waitFor(() => expect(row(id)).toBeTruthy());
    clickRowMenu(id, 'Delete');
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    expect(dialog.textContent).toContain(text);
    const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
    const confirm = within(dialog).getByRole('button', { name: 'Delete' });
    expect(cancel.querySelector('kbd')?.textContent).toBe('Esc');
    expect(confirm.querySelector('kbd')?.textContent).toBe('↵');
    expect(cancel.getAttribute('aria-keyshortcuts')).toBe('Escape');
    expect(confirm.getAttribute('aria-keyshortcuts')).toBe('Enter');
    expect(document.activeElement).toBe(confirm);
    fireEvent.keyDown(document.body, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('clipboard_record_update')).toHaveLength(0);
    clickRowMenu(id, 'Delete');
    fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Cancel' }));
    expect(calls('clipboard_record_update')).toHaveLength(0);
    const user = userEvent.setup();
    fireEvent.keyDown(row(id).querySelector('.history-row-select')!, { key: 'Backspace', code: 'Backspace', metaKey: true });
    const confirmDialog = await screen.findByRole('alertdialog');
    expect(document.activeElement).toBe(within(confirmDialog).getByRole('button', { name: 'Delete' }));
    await user.tab();
    expect(document.activeElement).toBe(within(confirmDialog).getByRole('button', { name: 'Cancel' }));
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('clipboard_record_update')).toHaveLength(0);
    fireEvent.keyDown(row(id).querySelector('.history-row-select')!, { key: 'Backspace', code: 'Backspace', metaKey: true });
    const reopenedDialog = await screen.findByRole('alertdialog');
    expect(document.activeElement).toBe(within(reopenedDialog).getByRole('button', { name: 'Delete' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: id, action: 'delete' }));
  });

  it('previews the focused record without restoring the record', async () => {
    bridge.snapshot.window.clipboardDetailVisible = false;
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    const target = within(row('first')).getByRole('button', { name: /Clipboard: Saved text/ });
    act(() => target.focus());
    fireEvent.mouseMove(row('pinned'));
    fireEvent.keyDown(target, { key: ' ', code: 'Space' });
    expect(calls('records_details_toggle').at(-1)?.[1]).toEqual({ recordId: 'first' });
    expect(calls('clipboard_record_use')).toHaveLength(0);
    fireEvent.keyDown(target, { key: 'c', code: 'KeyC', metaKey: true, shiftKey: true });
    fireEvent.keyDown(target, { key: 'Enter', code: 'Enter', shiftKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(0);
    fireEvent.keyDown(screen.getByRole('searchbox'), { key: 'p', code: 'KeyP', metaKey: true });
    fireEvent.keyDown(target, { key: 'p', code: 'KeyP', metaKey: true, isComposing: true });
    expect(calls('clipboard_record_update')).toHaveLength(0);
  });

  it('uses a remapped preview and guarded deletion while ignoring disabled shortcuts', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    const target = within(row('first')).getByRole('button', { name: /Clipboard: Saved text/ });
    const binding = (code: string, enabled = true) => ({ enabled, binding: { code, modifiers: ['alt' as const] } });
    const shortcuts = { ...bridge.snapshot.clipboardControls.shortcuts, preview: binding('KeyJ'), favorite: binding('KeyL', false), delete: binding('KeyM') };
    await emit('clipboard_controls_changed', { shortcuts });
    act(() => target.focus());
    const press = (node: Element, code: string, repeat = false) => fireEvent.keyDown(node, { key: code.slice(-1).toLowerCase(), code, altKey: true, repeat });
    expect(fireEvent.keyDown(target, { key: ' ', code: 'Space' })).toBe(false);
    fireEvent.keyDown(target, { key: 'c', code: 'KeyC', metaKey: true, shiftKey: true });
    fireEvent.keyDown(target, { key: 'Enter', code: 'Enter', shiftKey: true });
    press(target, 'KeyL');
    fireEvent.keyDown(target, { key: 'Backspace', code: 'Backspace', altKey: true });
    expect(calls('records_details_toggle')).toHaveLength(0);
    expect(calls('clipboard_record_use')).toHaveLength(0);
    expect(calls('clipboard_record_update')).toHaveLength(0);
    press(target, 'KeyJ');
    expect(calls('records_details_toggle').at(-1)?.[1]).toEqual({ recordId: 'first' });
    expect(calls('clipboard_record_update')).toHaveLength(0);
    act(() => target.focus());
    press(target, 'KeyM', true);
    expect(calls('clipboard_record_update')).toHaveLength(0);
    press(target, 'KeyM');
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'delete' }));
  });

  it('applies remapped pin to the focused record and retains focus after it moves', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    const target = within(row('first')).getByRole('button', { name: /Clipboard: Saved text/ });
    const shortcuts = bridge.snapshot.clipboardControls.shortcuts;
    await emit('clipboard_controls_changed', { shortcuts: { ...shortcuts, pin: { enabled: true, binding: { code: 'KeyJ', modifiers: ['alt'] } }, favorite: { ...shortcuts.favorite, enabled: false } } });
    act(() => target.focus());
    fireEvent.keyDown(target, { key: 'p', code: 'KeyP', metaKey: true });
    fireEvent.keyDown(target, { key: 'd', code: 'KeyD', metaKey: true });
    expect(calls('clipboard_record_update')).toHaveLength(0);
    fireEvent.keyDown(target, { key: 'j', code: 'KeyJ', altKey: true });
    await waitFor(() => expect(row('first').classList.contains('pinned')).toBe(true));
    expect(document.activeElement).toBe(row('first').querySelector('.history-row-select'));
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const help = screen.getByRole('dialog', { name: 'Shortcuts' });
    expect(help.textContent).toContain('Paste↵');
    expect(help.textContent).toContain('Pin / Unpin⌥ J');
    expect(help.textContent).not.toContain('Bookmark / Unbookmark');
  });

  it('deletes on the first deliberate keystroke and moves focus to the next record', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    const remove = (target: Element, repeat = false) => fireEvent.keyDown(target, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat });
    const protectedRow = row('pinned').querySelector<HTMLButtonElement>('.history-row-select')!;
    const target = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    act(() => target.focus());
    remove(target, true);
    expect(calls('clipboard_record_update')).toHaveLength(0);
    remove(target);
    await waitFor(() => expect(row('first')).toBeNull());
    expect(calls('clipboard_record_update').map(([, args]) => args)).toEqual([{ recordId: 'first', action: 'delete' }]);
    expect(document.activeElement).toBe(protectedRow);
  });

  it('toggles shortcut help, closes it before hiding the card, and dismisses outside', async () => {
    const user = userEvent.setup(); await mount('clipboard');
    const keyboard = screen.getByRole('button', { name: 'Shortcuts' });
    await user.click(keyboard);
    expect(screen.getByRole('dialog', { name: 'Shortcuts' }).textContent).toContain('Paste↵');
    expect(keyboard.querySelector('[data-symbol="keyboard"]')).toBeTruthy();
    fireEvent.keyDown(keyboard, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(calls('window_hide')).toHaveLength(0);
    expect(document.activeElement).toBe(keyboard);
    await user.click(keyboard);
    fireEvent.pointerDown(screen.getByRole('searchbox'));
    expect(screen.queryByRole('dialog')).toBeNull();
    await user.click(keyboard);
    await user.click(keyboard);
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('subscribes before loading real records and separates pinned rows', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(bridge.listen.mock.invocationCallOrder[bridge.listen.mock.calls.findIndex(([name]) => name === 'clipboard_changed')]).toBeLessThan(bridge.invoke.mock.invocationCallOrder[bridge.invoke.mock.calls.findIndex(([name]) => name === 'clipboard_query')]);
    expect(row('pinned').parentElement?.className).toContain('history-pinned');
    expect(row('first').parentElement?.className).toContain('history-items');
    expect(screen.queryByText('Sample mode')).toBeNull();
  });

  it('uses the shared toolbar and pure content row styling without a header bar or separate type icon', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(document.querySelector('.clipboard-panel')?.classList.contains('history-panel')).toBe(true);
    const wordmark = within(document.querySelector<HTMLElement>('.history-toolbar')!).getByRole('img', { name: 'Nami' });
    expect(wordmark.classList.contains('history-wordmark')).toBe(true);
    expect(wordmark.textContent).toBe('');
    expect(wordmark.hasAttribute('data-tauri-drag-region')).toBe(true);
    expect(wordmark.style.getPropertyValue('--wordmark-url')).toContain('toolbar-nami-wordmark.svg');
    expect(getComputedStyle(wordmark).width).toBe('48px');
    expect(getComputedStyle(wordmark).height).toBe('20px');
    expect(document.querySelector('.history-toolbar .history-search .history-symbol')).toBeTruthy();
    expect(row('first').querySelector('.history-row-heading')).toBeNull();
    expect(row('first').querySelector('.history-preview')).toBeTruthy();
    expect(row('first').querySelector('.history-row-actions')).toBeNull();
    expect(document.querySelector('.clipboard-kind-icon')).toBeNull();
  });

  it('shares the history fallback mark and preserves real source application icons in RecordHeading', () => {
    const view = render(<>
      <RecordHeading date={records[0].date} label="Unknown" sourceApp={null} />
      <RecordHeading date={records[1].date} label="Synthetic Source" sourceApp={{ name: 'Synthetic Source', iconDataUrl: 'data:image/png;base64,c3ludGhldGlj' }} />
    </>);
    expect(within(view.container).queryByRole('img', { name: 'Nami' })).toBeNull();
    expect(within(view.container).getByText('Unknown')).toBeTruthy();
    const source = within(view.container).getByRole('img', { name: 'Synthetic Source' });
    expect(source.getAttribute('src')).toBe('data:image/png;base64,c3ludGhldGlj');
    expect(source.classList.contains('history-symbol')).toBe(false);
    fireEvent.error(source);
    const recovered = within(view.container).getByRole('img', { name: 'Synthetic Source' });
    expect(recovered.classList.contains('history-symbol')).toBe(true);
    expect(recovered.style.getPropertyValue('--symbol-url')).toContain('reference-nami.png');
  });

  it('queries search and bookmarks in the database and clears search', async () => {
    const user = userEvent.setup(); await mount('clipboard');
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'synthetic' } });
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: 'synthetic', favoritesOnly: false, cursor: null }));
    await waitFor(() => expect(listRows()).toHaveLength(1));
    await user.click(screen.getByRole('button', { name: 'Clear search' }));
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(document.activeElement).toBe(screen.getByRole('searchbox'));
    await user.click(filterTrigger());
    await user.click(screen.getByRole('option', { name: 'Tag 1' }));
    await waitFor(() => expect(listRows()).toHaveLength(1));
    expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: '', favoritesOnly: true, bookmarkId: 'bm-1', cursor: null });
  });

  it('switches cached filters immediately without an activity beam or another database round trip', async () => {
    queryHandler = async (request) => {
      const onlyBm = Boolean(request.favoritesOnly || request.bookmarkId);
      return { ...page(request.query, onlyBm, request.kind, request.bookmarkId), hasMore: !onlyBm, cursor: onlyBm ? null : cursor };
    };
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    const firstNode = row('first');
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    queryHandler = async () => { throw new Error('switch must not query'); };
    selectFooterFilter('all');
    expect(row('first')).toBe(firstNode);
    expect(listRows()).toHaveLength(2);
    expect(screen.queryByRole('progressbar')).toBeNull();
    const queries = calls('clipboard_query').length;
    selectFooterFilter('bookmark:bm-1');
    expect(firstNode.hidden).toBe(true);
    expect(listRows()).toHaveLength(1);
    expect(calls('clipboard_query')).toHaveLength(queries);
    records[0].isFavorite = true;
    records[0].bookmarkId = 'bm-1';
    queryHandler = undefined;
    await emit('clipboard_changed', 8);
    await waitFor(() => expect(listRows()).toHaveLength(2));
    selectFooterFilter('all');
    await waitFor(() => expect(calls('clipboard_query')).toHaveLength(queries + 2));
  });

  it('rejects a late refresh after switching to a cached page and resets views on search', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    selectFooterFilter('all');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    let finish: (value: ClipboardPage) => void = () => {};
    queryHandler = async () => new Promise((resolve) => { finish = resolve; });
    await emit('clipboard_changed', 9);
    // A cache invalidation needs authoritative data; a newer search must win over that response.
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'Saved' } });
    queryHandler = undefined;
    await waitFor(() => expect(listRows()).toHaveLength(1));
    await act(async () => finish(page('', false)));
    expect(listRows()).toHaveLength(1);
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(0));
    expect(row('pinned').hidden).toBe(true);
  });

  it('keeps native image nodes mounted across bookmark filter switches without redundant queries', async () => {
    const pageSize = 2;
    records = Array.from({ length: pageSize + 1 }, (_, index) => ({ ...records[0], id: `record-${index}`, isFavorite: index === pageSize, bookmarkId: index === pageSize ? 'bm-1' : null, sourceApp: { name: 'Synthetic', iconDataUrl: 'data:image/png;base64,c3ludGhldGlj' } }));
    queryHandler = async (request) => request.bookmarkId
      ? page(request.query, true, request.kind, request.bookmarkId)
      : { ...page(request.query, request.favoritesOnly), records: records.slice(0, pageSize), hasMore: true, cursor };
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(pageSize));
    const original = row('record-0'); const source = original.querySelector('img');
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    selectFooterFilter('all');
    const queries = calls('clipboard_query').length;
    for (let index = 0; index < 8; index++) {
      selectFooterFilter('bookmark:bm-1');
      expect(listRows()).toHaveLength(1); expect(row(`record-${pageSize}`).hidden).toBe(false);
      selectFooterFilter('all');
      expect(listRows()).toHaveLength(pageSize); expect(row('record-0')).toBe(original);
      expect(original.querySelector('img')).toBe(source);
    }
    expect(calls('clipboard_query')).toHaveLength(queries);
    expect(document.querySelectorAll('.clipboard-panel .history-row')).toHaveLength(pageSize + 1);
  });

  it('keeps pinned order when pasting a pinned record while moving unpinned pasted records to top', async () => {
    records = [
      { id: 'plain-new', kind: 'text', text: 'Newer text', date: '2020-01-02T00:00:00Z', isFavorite: false, isPinned: false },
      { id: 'plain-old', kind: 'text', text: 'Older text', date: '2020-01-01T00:00:00Z', isFavorite: false, isPinned: false },
      { id: 'pin-new', kind: 'files', text: '/tmp/newer.txt', date: '2020-01-02T00:00:00Z', isFavorite: true, isPinned: true },
      { id: 'pin-old', kind: 'files', text: '/tmp/older.txt', date: '2020-01-01T00:00:00Z', isFavorite: true, isPinned: true },
    ];
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(ids()).toEqual(['pin-new', 'pin-old', 'plain-new', 'plain-old']));
    await act(async () => fireEvent.click(row('pin-old').querySelector('.history-row-select')!));
    expect(ids()).toEqual(['pin-new', 'pin-old', 'plain-new', 'plain-old']);
    await act(async () => fireEvent.click(within(row('plain-old')).getByRole('button', { name: 'Clipboard: Older text' })));
    expect(ids()).toEqual(['pin-new', 'pin-old', 'plain-old', 'plain-new']);
  });

  it('keeps a newly captured image ahead of an image reused earlier', async () => {
    records = [
      { id: 'img-b', kind: 'image', text: '', date: '2020-01-02T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
      { id: 'img-a', kind: 'image', text: '', date: '2020-01-01T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
    ];
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(ids()).toEqual(['img-b', 'img-a']));
    await act(async () => fireEvent.click(row('img-a').querySelector('.history-row-select')!));
    expect(ids()).toEqual(['img-a', 'img-b']);
    records = [
      { id: 'img-c', kind: 'image', text: '', date: '2099-01-01T00:00:00.000Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'img-b', kind: 'image', text: '', date: '2020-01-02T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
      { id: 'img-a', kind: 'image', text: '', date: '2020-01-01T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
    ];
    await emit('clipboard_changed', 3);
    await waitFor(() => expect(ids()).toEqual(['img-c', 'img-b', 'img-a']));
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(ids()).toEqual(['img-b', 'img-a']));
  });

  it('requeries unknown pin order across kind caches while retaining the browsed bookmark depth', async () => {
    const sample:ClipboardRecord={id:'a',kind:'text',text:'A',date:'2020-01-01T00:00:00Z',isFavorite:false,bookmarkId:null,isPinned:true};
    records=[sample,...Array.from({length:102},(_,index)=>({...sample,id:`b-${index}`,kind:'files' as const,text:`/tmp/b-${index}`,isFavorite:true,bookmarkId:'bm-1'}))];
    queryHandler=async(request)=>{
      const onlyBm = Boolean(request.favoritesOnly || request.bookmarkId);
      const matching=records.filter(record=>(!onlyBm||record.bookmarkId==='bm-1'||record.isFavorite)&&(!request.kind||record.kind===request.kind));
      return {records:matching.slice(request.cursor?100:0,request.cursor?200:100),totalRecords:matching.length,hasMore:!request.cursor&&matching.length>100,cursor:!request.cursor&&matching.length>100?cursor:null};
    };
    const view=renderHook(({bookmarkId,kind}:{bookmarkId:string|null;kind:ClipboardKind|null})=>useClipboard(true,'',bookmarkId,()=>true,kind),{initialProps:{bookmarkId:'bm-1' as string|null,kind:null as ClipboardKind|null}});
    await waitFor(()=>expect(view.result.current.page.records).toHaveLength(100));
    await act(async()=>{await view.result.current.loadMore();});
    expect(view.result.current.page.records).toHaveLength(102);
    view.rerender({bookmarkId:null,kind:'text'});
    await waitFor(()=>expect(view.result.current.page.records.map(({id})=>id)).toEqual(['a']));
    const before=calls('clipboard_query').length;
    await act(async()=>{await view.result.current.setBookmark('a','bm-1');});
    expect(calls('clipboard_query')).toHaveLength(before);
    view.rerender({bookmarkId:'bm-1',kind:null});
    await waitFor(()=>expect(view.result.current.page.records).toHaveLength(103));
    expect(view.result.current.page.records[0].id).toBe('a');
    expect(view.result.current.page.records[102].id).toBe('b-101');
    expect(calls('clipboard_query')).toHaveLength(before+2);
  });

  it('inserts a newly bookmarked pin by the known All order without disturbing a scrolled page', async () => {
    records = [
      { id:'a',kind:'text',text:'A',date:'2020-01-01T00:00:00Z',isFavorite:false,bookmarkId:null,isPinned:true },
      { id:'b',kind:'text',text:'B',date:'2020-01-02T00:00:00Z',isFavorite:true,bookmarkId:'bm-1',isPinned:true },
    ];
    const view=renderHook(({bookmarkId})=>useClipboard(true,'',bookmarkId,()=>true),{initialProps:{bookmarkId:null as string|null}});
    await waitFor(()=>expect(view.result.current.page.records).toHaveLength(2));
    view.rerender({bookmarkId:'bm-1'});
    await waitFor(()=>expect(view.result.current.page.records.map(({id})=>id)).toEqual(['b']));
    view.rerender({bookmarkId:null});
    await waitFor(()=>expect(view.result.current.page.records.map(({id})=>id)).toEqual(['a','b']));
    const queries=calls('clipboard_query').length;
    await act(async()=>{await view.result.current.setBookmark('a','bm-1');});
    expect(view.result.current.page.records.map(({id})=>id)).toEqual(['a','b']);
    view.rerender({bookmarkId:'bm-1'});
    await waitFor(()=>expect(view.result.current.page.records.map(({id})=>id)).toEqual(['a','b']));
    expect(calls('clipboard_query')).toHaveLength(queries);
  });

  it('accepts the acknowledged copy order when a later pin has an older display date', async () => {
    records = [
      { id: 'a', kind: 'text', text: 'A', date: '2020-01-02T00:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true },
      { id: 'b', kind: 'text', text: 'B', date: '2020-01-01T00:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true },
    ];
    const view = renderHook(() => useClipboard(true, '', null));
    await waitFor(() => expect(view.result.current.page.records).toHaveLength(2));
    act(() => view.result.current.noteCopied('b'));
    const copiedDate = new Date(Date.now() - 10).toISOString();
    records = [records[0], { ...records[1], date: copiedDate }];
    await emit('clipboard_changed', 100);
    await waitFor(() => expect(view.result.current.page.records.map(({ id }) => id)).toEqual(['a', 'b']));
    expect(view.result.current.page.records[1].date).toBe(copiedDate);
  });

  it('keeps the clicked record first while the returned page is still older', async () => {
    records = [
      { id: 'img-b', kind: 'image', text: '', date: '2020-01-02T00:00:00.000Z', isFavorite: false, isPinned: false },
      { id: 'img-a', kind: 'image', text: '', date: '2020-01-01T00:00:00.000Z', isFavorite: false, isPinned: false },
    ];
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(ids()).toEqual(['img-b', 'img-a']));
    await act(async () => fireEvent.click(row('img-a').querySelector('.history-row-select')!));
    records = [
      { id: 'img-b', kind: 'image', text: 'refreshed', date: '2020-01-02T00:00:00.000Z', isFavorite: false, isPinned: false },
      { id: 'img-a', kind: 'image', text: '', date: '2020-01-01T00:00:00.000Z', isFavorite: false, isPinned: false },
    ];
    await emit('clipboard_changed', 4);
    await waitFor(() => expect(within(row('img-b')).getByRole('button', { name: 'Clipboard: refreshed' })).toBeTruthy());
    expect(ids()).toEqual(['img-a', 'img-b']);
  });

  it('keeps a stale click on this page and a newer favorite on the other page', async () => {
    records = [
      { id: 'img-new', kind: 'image', text: '', date: '2099-01-01T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
      { id: 'img-b', kind: 'image', text: '', date: '2020-01-02T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
      { id: 'img-a', kind: 'image', text: '', date: '2020-01-01T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
    ];
    let refreshed = false;
    queryHandler = async (request) => (request.favoritesOnly || request.bookmarkId)
      ? page(request.query, true, request.kind, request.bookmarkId)
      : {
          records: [
            { id: 'img-b', kind: 'image', text: refreshed ? 'refreshed' : '', date: '2020-01-02T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
            { id: 'img-a', kind: 'image', text: '', date: '2020-01-01T00:00:00.000Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
          ],
          cursor: null,
          hasMore: false,
          totalRecords: 2,
        };
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(ids()).toEqual(['img-b', 'img-a']));
    await act(async () => fireEvent.click(row('img-a').querySelector('.history-row-select')!));
    refreshed = true;
    await emit('clipboard_changed', 5);
    await waitFor(() => expect(within(row('img-b')).getByRole('button', { name: 'Clipboard: refreshed' })).toBeTruthy());
    expect(ids()).toEqual(['img-a', 'img-b']);
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(ids()).toEqual(['img-new', 'img-b', 'img-a']));
  });

  it('still moves a clicked record to the top when closing the panel ends the session first', async () => {
    records = [
      { id: 'plain-new', kind: 'text', text: 'Newer text', date: '2020-01-02T00:00:00Z', isFavorite: false, isPinned: false },
      { id: 'plain-old', kind: 'text', text: 'Older text', date: '2020-01-01T00:00:00Z', isFavorite: false, isPinned: false },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    let finish: (value: { status: string; copyStatus: string; code: null }) => void = () => {};
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => name === 'clipboard_record_use' ? new Promise((resolve) => { finish = resolve; }) : original(name, args));
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(ids()).toEqual(['plain-new', 'plain-old']));
    fireEvent.click(within(row('plain-old')).getByRole('button', { name: 'Clipboard: Older text' }));
    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await act(async () => finish({ status: 'dispatched', copyStatus: 'current', code: null }));
    expect(ids()).toEqual(['plain-old', 'plain-new']);
  });

  it('leaves the order unchanged when a click does not write the clipboard', async () => {
    records = [
      { id: 'plain-new', kind: 'text', text: 'Newer text', date: '2020-01-02T00:00:00Z', isFavorite: false, isPinned: false },
      { id: 'plain-old', kind: 'text', text: 'Older text', date: '2020-01-01T00:00:00Z', isFavorite: false, isPinned: false },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => name === 'clipboard_record_use' ? { status: 'failed', copyStatus: 'not_written', code: 'clipboard_write' } : original(name, args));
    const ids = () => [...listRows()].map((element) => (element as HTMLElement).dataset.recordId);
    await mount('clipboard');
    await waitFor(() => expect(ids()).toEqual(['plain-new', 'plain-old']));
    await act(async () => fireEvent.click(within(row('plain-old')).getByRole('button', { name: 'Clipboard: Older text' })));
    expect(ids()).toEqual(['plain-new', 'plain-old']);
  });

  it('keeps dispatched, manual-paste, write-failure, and superseded outcomes free of floating captions', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    let status = 'dispatched';
    let copyStatus = 'current';
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => name === 'clipboard_record_use' ? { status, copyStatus, code: null } : original(name, args));
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    await act(async () => fireEvent.click(row('first').querySelector('.history-row-select')!));
    expect(document.querySelector('.record-feedback')).toBeNull();
    status = 'failed';
    await act(async () => fireEvent.click(row('first').querySelector('.history-row-select')!));
    expect(document.querySelector('.record-feedback')).toBeNull();
    expect(screen.queryByText(/Press ⌘V to paste manually/i)).toBeNull();
    copyStatus = 'not_written';
    await act(async () => fireEvent.click(row('first').querySelector('.history-row-select')!));
    expect(document.querySelector('.record-feedback')).toBeNull();
    await emit('clipboard_use_failed', { status: 'failed', copyStatus: 'superseded', code: 'clipboard_changed' });
    expect(document.querySelector('.record-feedback')).toBeNull();
  });

  it('patches favorite updates in place across cached pages and refreshes only once on pin update', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    selectFooterFilter('all');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const initial = calls('clipboard_query').length;
    fireEvent.contextMenu(row('first'));
    await act(async () => fireEvent.click(screen.getByRole('menuitem', { name: 'Tag' })));
    await waitFor(() => expect(row('first').querySelector('.history-row-select')?.getAttribute('aria-description')).toBe('Tagged'));
    expect(calls('clipboard_query')).toHaveLength(initial);
    selectFooterFilter('bookmark:bm-1');
    expect(listRows()).toHaveLength(2);
    expect(calls('clipboard_query')).toHaveLength(initial);
    selectFooterFilter('all');
    fireEvent.contextMenu(row('first'));
    await act(async () => fireEvent.click(screen.getByRole('menuitem', { name: 'Pin' })));
    await waitFor(() => expect(row('first').classList.contains('pinned')).toBe(true));
    expect(calls('clipboard_query')).toHaveLength(initial + 1);
  });

  it('uses record IDs for pasting and persists record actions', async () => {
    const user = userEvent.setup(); await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    await user.click(within(row('first')).getByRole('button', { name: 'Clipboard: Saved text' }));
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });
    clickRowMenu('first', 'Tag');
    await waitFor(() => expect(row('first').querySelector('.history-row-select')?.getAttribute('aria-description')).toBe('Tagged'));
    clickRowMenu('first', 'Remove tag');
    clickRowMenu('first', 'Pin');
    await waitFor(() => expect(row('first').parentElement?.className).toContain('history-pinned'));
    clickRowMenu('first', 'Unpin');
    await waitFor(() => expect(row('first').parentElement?.className).toContain('history-items'));
    clickRowMenu('first', 'Delete');
    await waitFor(() => expect(row('first')).toBeNull());
  });

  it('retains small default-page row instances through search and restores them immediately without another query', async () => {
    const sample = records[0];
    records = Array.from({ length: 20 }, (_, index) => ({ ...sample, id: `home-${index}`, text: `Home text ${index}` }));
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(20));
    const first = row('home-0'); const last = row('home-19');
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'Home text 19' } });
    await waitFor(() => expect(listRows()).toHaveLength(1));
    expect(row('home-0')).toBe(first);
    expect(first.hidden).toBe(true);
    expect(row('home-19')).toBe(last);
    const queries = calls('clipboard_query').length;
    fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));
    expect(listRows()).toHaveLength(20);
    expect(row('home-0')).toBe(first);
    expect(row('home-19')).toBe(last);
    expect(calls('clipboard_query')).toHaveLength(queries);
    expect(screen.queryByRole('progressbar')).toBeNull();
  });

  it('restores only the authoritative default first page with its original pagination cursor', async () => {
    const sample = records[0];
    records = Array.from({ length: 202 }, (_, index) => ({ ...sample, id: `home-${index}`, text: `Home text ${index}` }));
    const secondCursor = { ...cursor, sequence: 200 };
    queryHandler = async (request) => request.query ? { ...page(request.query), records: [records[99]] } : request.cursor ? { records: records.slice(100, 200), totalRecords: records.length, hasMore: true, cursor: secondCursor } : { records: records.slice(0, 100), totalRecords: records.length, hasMore: true, cursor };
    const hook = renderHook(({ query }) => useClipboard(true, query, null), { initialProps: { query: '' } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(100));
    await act(async () => hook.result.current.loadMore());
    expect(hook.result.current.page.records).toHaveLength(200);
    hook.rerender({ query: 'Home text 99' });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(1));
    const queried = calls('clipboard_query').length;
    hook.rerender({ query: '' });
    expect(hook.result.current.page.records).toHaveLength(100);
    expect(hook.result.current.page.cursor).toEqual(cursor);
    expect(hook.result.current.page.hasMore).toBe(true);
    expect(hook.result.current.retainedRecords).toHaveLength(100);
    expect(calls('clipboard_query')).toHaveLength(queried);
    await act(async () => hook.result.current.loadMore());
    expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ cursor });
  });

  it('invalidates the default page on data events and does not restore a stale default after search', async () => {
    const hook = renderHook(({ query }) => useClipboard(true, query, null), { initialProps: { query: '' } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(2));
    hook.rerender({ query: 'Saved' });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(1));
    records = records.filter(({ id }) => id !== 'first');
    await emit('clipboard_changed', 1);
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(0));
    let finish: (value: ClipboardPage) => void = () => {};
    queryHandler = async () => new Promise((resolve) => { finish = resolve; });
    const queried = calls('clipboard_query').length;
    hook.rerender({ query: '' });
    expect(calls('clipboard_query')).toHaveLength(queried + 1);
    expect(hook.result.current.page.records).toHaveLength(0);
    expect(hook.result.current.showActivity).toBe(false);
    await act(async () => finish(page()));
    expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['pinned']);
  });

  it('keeps current record fields ahead of retained defaults and removes explicitly deleted cached rows', async () => {
    const hook = renderHook(({ query }) => useClipboard(true, query, null), { initialProps: { query: '' } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(2));
    records[0] = { ...records[0], title: 'Current title', text: 'Saved current text' };
    hook.rerender({ query: 'Saved' });
    await waitFor(() => expect(hook.result.current.page.records[0]?.title).toBe('Current title'));
    expect(hook.result.current.retainedRecords.find(({ id }) => id === 'first')?.text).toBe('Saved current text');
    expect(hook.result.current.retainedRecords.find(({ id }) => id === 'first')?.title).toBe('Current title');
    await act(async () => hook.result.current.update('first', 'delete'));
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(0));
    expect(hook.result.current.retainedRecords.some(({ id }) => id === 'first')).toBe(false);
    let finish: (value: ClipboardPage) => void = () => {};
    queryHandler = async () => new Promise((resolve) => { finish = resolve; });
    const queried = calls('clipboard_query').length;
    hook.rerender({ query: '' });
    expect(calls('clipboard_query')).toHaveLength(queried + 1);
    expect(hook.result.current.page.records.some(({ id }) => id === 'first')).toBe(false);
    await act(async () => finish(page()));
    expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['pinned']);
  });

  it('invalidates the default page for local edits and keeps the edited row fields while hidden', async () => {
    const hook = renderHook(({ query }) => useClipboard(true, query, null), { initialProps: { query: '' } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(2));
    hook.rerender({ query: 'Saved' });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(1));
    records[0] = { ...records[0], title: 'Edited title', text: 'Changed content' };
    act(() => hook.result.current.applyEdit('first', { title: 'Edited title', text: 'Changed content' }));
    expect(hook.result.current.page.records).toHaveLength(0);
    expect(hook.result.current.retainedRecords.find(({ id }) => id === 'first')).toMatchObject({ title: 'Edited title', text: 'Changed content' });
    let finish: (value: ClipboardPage) => void = () => {};
    queryHandler = async () => new Promise((resolve) => { finish = resolve; });
    const queried = calls('clipboard_query').length;
    hook.rerender({ query: '' });
    expect(calls('clipboard_query')).toHaveLength(queried + 1);
    expect(hook.result.current.page.records).toHaveLength(0);
    await act(async () => finish(page()));
    expect(hook.result.current.page.records[0]).toMatchObject({ title: 'Edited title', text: 'Changed content' });
  });

  it('does not revalidate a default response that raced a deferred data-change event', async () => {
    let finish: (value: ClipboardPage) => void = () => {};
    queryHandler = async () => new Promise((resolve) => { finish = resolve; });
    const hook = renderHook(({ query }) => useClipboard(true, query, null, () => true), { initialProps: { query: '' } });
    await waitFor(() => expect(calls('clipboard_query')).toHaveLength(1));
    await emit('clipboard_changed', 1);
    await act(async () => finish(page()));
    expect(hook.result.current.page.records).toHaveLength(2);
    queryHandler = undefined;
    hook.rerender({ query: 'Saved' });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(1));
    const queried = calls('clipboard_query').length;
    hook.rerender({ query: '' });
    expect(calls('clipboard_query')).toHaveLength(queried + 1);
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(2));
  });

  it('restores the default query immediately without a clear-search debounce or activity and rejects late search results', async () => {
    const hook = renderHook(({ query }) => useClipboard(true, query, null), { initialProps: { query: 'Saved' } });
    await waitFor(() => expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['first']));
    let finishSearch: (value: ClipboardPage) => void = () => {};
    let finishDefault: (value: ClipboardPage) => void = () => {};
    queryHandler = (request) => new Promise((resolve) => { if (request.query) finishSearch = resolve; else finishDefault = resolve; });
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      const initialQueries = calls('clipboard_query').length;
      hook.rerender({ query: 'slow' });
      expect(calls('clipboard_query')).toHaveLength(initialQueries);
      act(() => vi.advanceTimersByTime(149));
      expect(calls('clipboard_query')).toHaveLength(initialQueries);
      act(() => vi.advanceTimersByTime(1));
      expect(calls('clipboard_query')).toHaveLength(initialQueries + 1);
      expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: 'slow', favoritesOnly: false, cursor: null });
      hook.rerender({ query: '' });
      expect(calls('clipboard_query')).toHaveLength(initialQueries + 2);
      expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: '', favoritesOnly: false, cursor: null });
      expect(hook.result.current.showActivity).toBe(false);
      await act(async () => finishDefault(page()));
      expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['first', 'pinned']);
      expect(hook.result.current.loading).toBe(false);
      await act(async () => finishSearch({ records: [], totalRecords: 0, hasMore: false, cursor: null }));
      expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['first', 'pinned']);
      expect(hook.result.current.showActivity).toBe(false);
      act(() => vi.advanceTimersByTime(150));
      expect(calls('clipboard_query')).toHaveLength(initialQueries + 2);
    } finally { vi.useRealTimers(); }
  });

  it('keeps a newer search when an older result finishes late and refreshes current filters on capture', async () => {
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    let stale: (value: ClipboardPage) => void = () => {};
    queryHandler = async (request) => request.query === 'slow' ? new Promise((resolve) => { stale = resolve; }) : page(request.query, request.favoritesOnly, request.kind);
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'slow' } });
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ query: 'slow' }));
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'Saved' } });
    await waitFor(() => expect(listRows()).toHaveLength(1));
    await act(async () => stale({ records: [], cursor: null, hasMore: false, totalRecords: 0 }));
    expect(listRows()).toHaveLength(1);
    records.push({ ...records[0], id: 'new', text: 'Saved capture' });
    await emit('clipboard_changed', 1);
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: 'Saved', favoritesOnly: false, cursor: null });
  });

  it('appends a page once without duplicating records', async () => {
    queryHandler = async (request) => request.cursor ? { ...page(), records: [records[0], { ...records[0], id: 'second' }, { ...records[0], id: 'second' }], hasMore: false } : { ...page(), cursor, hasMore: true };
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    scrollNearEnd();
    await waitFor(() => expect(listRows()).toHaveLength(3));
    expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ cursor });
  });

  it('discards an old page after a new search and blocks pagination during its debounce', async () => {
    let finishPage: (value: ClipboardPage) => void = () => {};
    queryHandler = async (request) => request.cursor ? new Promise((resolve) => { finishPage = resolve; }) : { ...page(request.query), cursor, hasMore: !request.query };
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    scrollNearEnd();
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'Saved' } });
    const scroller = document.querySelector('.history-list')!;
    Object.defineProperties(scroller, { clientHeight: { value: 100, configurable: true }, scrollHeight: { value: 100, configurable: true } });
    fireEvent.scroll(scroller);
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: 'Saved', favoritesOnly: false, cursor: null }));
    await waitFor(() => expect(listRows()).toHaveLength(1));
    await act(async () => finishPage({ ...page(), records: [{ ...records[0], id: 'stale-page' }] }));
    expect(listRows()).toHaveLength(1);
    expect(row('stale-page')).toBeNull();
  });

  it('renders single-line comma-joined filenames with fanned native icon stacks and missing states', async () => {
    records = [
      { ...records[0], id: 'single-file', kind: 'files', text: 'truncated path summary' },
      { ...records[0], id: 'single-folder', kind: 'files', text: 'folder summary' },
      { ...records[0], id: 'multi-files', kind: 'files', text: 'files summary' },
      { ...records[0], id: 'multi-folders', kind: 'files', text: 'folders summary' },
      { ...records[0], id: 'mixed-items', kind: 'files', text: 'mixed summary' },
      { ...records[0], id: 'truncated-mixed', kind: 'files', text: 'many summary' },
    ];
    const fileIcon = 'data:image/png;base64,ZmlsZQ==';
    const folderIcon = 'data:image/png;base64,Zm9sZGVy';
    const payloads: Record<string, unknown> = {
      'single-file': {
        entries: [{ path: '/synthetic/report.pdf', name: 'report.pdf', exists: true, isDir: false, isImage: false, iconDataUrl: null }],
        totalCount: 1,
        hasFiles: true,
        hasFolders: false,
        stackIcons: [{ isDir: false, exists: true, iconDataUrl: fileIcon }],
      },
      'single-folder': {
        entries: [{ path: '/synthetic/deleted-folder', name: 'deleted-folder', exists: false, isDir: true, isImage: false, iconDataUrl: null }],
        totalCount: 1,
        hasFiles: false,
        hasFolders: true,
        stackIcons: [{ isDir: true, exists: false, iconDataUrl: null }],
      },
      'multi-files': {
        entries: [
          { path: '/synthetic/alpha.txt', name: 'alpha.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
          { path: '/synthetic/beta.pdf', name: 'beta.pdf', exists: true, isDir: false, isImage: false, iconDataUrl: null },
        ],
        totalCount: 2,
        hasFiles: true,
        hasFolders: false,
        stackIcons: [
          { isDir: false, exists: true, iconDataUrl: fileIcon },
          { isDir: false, exists: true, iconDataUrl: fileIcon },
        ],
      },
      'multi-folders': {
        entries: [
          { path: '/synthetic/opencode', name: 'opencode', exists: true, isDir: true, isImage: false, iconDataUrl: null },
          { path: '/synthetic/LenSnip', name: 'LenSnip', exists: true, isDir: true, isImage: false, iconDataUrl: null },
        ],
        totalCount: 2,
        hasFiles: false,
        hasFolders: true,
        stackIcons: [
          { isDir: true, exists: true, iconDataUrl: folderIcon },
          { isDir: true, exists: true, iconDataUrl: folderIcon },
        ],
      },
      'mixed-items': {
        entries: [
          { path: '/synthetic/opencode', name: 'opencode', exists: true, isDir: true, isImage: false, iconDataUrl: null },
          { path: '/synthetic/Nami', name: 'Nami', exists: true, isDir: false, isImage: false, iconDataUrl: null },
          { path: '/synthetic/missing.png', name: 'missing.png', exists: false, isDir: false, isImage: true, iconDataUrl: null },
        ],
        totalCount: 3,
        hasFiles: true,
        hasFolders: true,
        stackIcons: [
          { isDir: true, exists: true, iconDataUrl: folderIcon },
          { isDir: false, exists: true, iconDataUrl: fileIcon },
          { isDir: false, exists: false, iconDataUrl: fileIcon },
        ],
      },
      'truncated-mixed': {
        entries: [
          { path: '/synthetic/one.txt', name: 'one.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
          { path: '/synthetic/two.txt', name: 'two.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
        ],
        totalCount: 30,
        hasFiles: true,
        hasFolders: true,
        stackIcons: [
          { isDir: false, exists: true, iconDataUrl: fileIcon },
          { isDir: true, exists: true, iconDataUrl: folderIcon },
          { isDir: false, exists: true, iconDataUrl: fileIcon },
        ],
      },
    };
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => (
      name === 'clipboard_files' ? payloads[(args as { recordId: string }).recordId] : original(name, args)
    ));
    await mount('clipboard');
    await screen.findByText('report.pdf');

    // Every file record renders exactly one line regardless of item count.
    for (const id of Object.keys(payloads)) {
      expect(row(id).querySelectorAll('.clipboard-file')).toHaveLength(1);
    }

    // 1) Single file renders 1 native 22x22 icon
    const singleFileIcon = row('single-file').querySelector<HTMLElement>('.clipboard-file-icon-single')!;
    expect(singleFileIcon.dataset.fileIcon).toBe('file');
    expect(singleFileIcon.querySelector('img.clipboard-file-icon-img')?.getAttribute('src')).toBe(fileIcon);
    expect(row('single-file').querySelector('.clipboard-file')?.getAttribute('title')).toBeNull();
    expect(row('single-file').querySelectorAll('[title]')).toHaveLength(0);
    expect(row('single-file').querySelector('.clipboard-file-name')?.textContent).toBe('report.pdf');
    expect(screen.queryByText('truncated path summary')).toBeNull();

    // 2) Single deleted folder keeps its folder icon (dimmed) with missing strikethrough state
    const singleFolder = row('single-folder').querySelector<HTMLElement>('.clipboard-file')!;
    expect(singleFolder.dataset.missing).toBe('true');
    expect(singleFolder.querySelector('.clipboard-row-icon')?.getAttribute('data-file-icon')).toBe('folder');
    expect(singleFolder.querySelector('.clipboard-row-icon svg.clipboard-row-icon-svg')).not.toBeNull();
    expect(singleFolder.querySelector('.clipboard-row-icon-missing')).toBeNull();
    expect(singleFolder.querySelector('.clipboard-file-name')?.textContent).toBe('deleted-folder');

    // 3) Multiple files render pure CSS count badge (no img / drop-shadow)
    const multiFilesSlot = row('multi-files').querySelector<HTMLElement>('.clipboard-file-count-slot')!;
    expect(multiFilesSlot.dataset.fileIcon).toBe('files');
    expect(multiFilesSlot.dataset.fileCount).toBe('2');
    expect(multiFilesSlot.querySelector('.clipboard-file-count-badge')?.textContent).toBe('2');
    expect(multiFilesSlot.querySelectorAll('img')).toHaveLength(0);
    expect(row('multi-files').querySelector('.clipboard-file-name')?.textContent).toBe('alpha.txt, beta.pdf');
    expect(row('multi-files').querySelector('.clipboard-file')?.getAttribute('title')).toBeNull();

    // 4) Multiple folders render count badge
    const multiFoldersSlot = row('multi-folders').querySelector<HTMLElement>('.clipboard-file-count-slot')!;
    expect(multiFoldersSlot.dataset.fileIcon).toBe('folders');
    expect(multiFoldersSlot.dataset.fileCount).toBe('2');
    expect(multiFoldersSlot.querySelector('.clipboard-file-count-badge')?.textContent).toBe('2');
    expect(row('multi-folders').querySelector('.clipboard-file-name')?.textContent).toBe('opencode, LenSnip');

    // 5) Mixed files + folders render count badge (3) + per-item missing state
    const mixedRow = row('mixed-items').querySelector<HTMLElement>('.clipboard-file')!;
    expect(mixedRow.dataset.missing).toBe('false');
    const mixedSlot = mixedRow.querySelector<HTMLElement>('.clipboard-file-count-slot')!;
    expect(mixedSlot.dataset.fileIcon).toBe('mixed');
    expect(mixedSlot.dataset.fileCount).toBe('3');
    expect(mixedSlot.querySelector('.clipboard-file-count-badge')?.textContent).toBe('3');
    expect(mixedRow.querySelector('.clipboard-file-name')?.textContent).toBe('opencode, Nami, missing.png');
    expect(within(mixedRow).getByText('missing.png').getAttribute('data-missing')).toBe('true');
    expect(within(mixedRow).getByText('opencode').getAttribute('data-missing')).toBeNull();

    // 6) Mixed classification from items beyond preview slice + trailing ellipsis + count badge
    const truncSlot = row('truncated-mixed').querySelector<HTMLElement>('.clipboard-file-count-slot')!;
    expect(truncSlot.dataset.fileIcon).toBe('mixed');
    expect(truncSlot.dataset.fileCount).toBe('30');
    expect(truncSlot.querySelector('.clipboard-file-count-badge')?.textContent).toBe('30');
    expect(row('truncated-mixed').querySelector('.clipboard-file-name')?.textContent).toBe('one.txt, two.txt, …');
    expect(calls('clipboard_image')).toHaveLength(0);
  });

  it('enforces unified 22x22 icon slots across text, color, email, unpreviewable image files, and >99 multi-file badges', async () => {
    const css = readFileSync('src/clipboard/clipboard.css', 'utf8') as string;
    expect(css).not.toContain('drop-shadow');
    expect(css).toContain('.clipboard-row-color-swatch { position: relative; display: block; width: 18px; height: 18px; border-radius: 5px; overflow: hidden; }');
    expect(css).toContain('.clipboard-row-color-swatch::after { content: \'\'; position: absolute; inset: 0; border-radius: inherit; background: var(--swatch-color); }');
    expect(css).toContain('.clipboard-row-color-swatch[data-swatch-tone=dark]::after { box-shadow: var(--swatch-rim-dark); }');
    expect(css).toContain('.clipboard-row-color-swatch[data-swatch-tone=light]::after { box-shadow: var(--swatch-rim-light); }');
    expect(css).toContain('.clipboard-row-icon-svg { width: 18px; height: 18px;');
    expect(css).not.toContain('.clipboard-row-icon-tinted');
    expect(css).toContain('.clipboard-file-thumb img { width: 100%; height: 100%; display: block; object-fit: cover;');

    records = [
      { id: 'u-text', date: '2026-12-04T00:00:06Z', kind: 'text', text: 'Plain sentence', title: '', isFavorite: false, isPinned: false },
      { id: 'u-color', date: '2026-12-04T00:00:05Z', kind: 'text', textSubtype: 'color', text: '#34C759', title: '', isFavorite: false, isPinned: false },
      { id: 'u-gmail', date: '2026-12-04T00:00:04Z', kind: 'text', textSubtype: 'email', text: 'user@gmail.com', title: '', isFavorite: false, isPinned: false },
      { id: 'u-icloud', date: '2026-12-04T00:00:03Z', kind: 'text', textSubtype: 'email', text: 'user@icloud.com', title: '', isFavorite: false, isPinned: false },
      { id: 'u-corrupt-img', date: '2026-12-04T00:00:02Z', kind: 'files', text: '["/tmp/corrupt.png"]', title: '', isFavorite: false, isPinned: false },
      { id: 'u-many-files', date: '2026-12-04T00:00:01Z', kind: 'files', text: '["/tmp/1.txt","/tmp/2.txt"]', title: '', isFavorite: false, isPinned: false },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_files') {
        const { recordId } = args as { recordId: string };
        if (recordId === 'u-corrupt-img') {
          return {
            entries: [{ path: '/tmp/corrupt.png', name: 'corrupt.png', exists: true, isDir: false, isImage: true, previewable: false, iconDataUrl: null }],
            totalCount: 1,
            hasFiles: true,
            hasFolders: false,
          };
        }
        return {
          entries: [
            { path: '/tmp/1.txt', name: '1.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
            { path: '/tmp/2.txt', name: '2.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
          ],
          totalCount: 120,
          hasFiles: true,
          hasFolders: false,
        };
      }
      return original(name, args);
    });
    await mount('clipboard');
    await screen.findByText('corrupt.png');

    expect(row('u-text').querySelector('.clipboard-row-icon svg.clipboard-row-icon-svg')).toBeTruthy();
    expect(row('u-text').querySelector('.clipboard-row-icon-tinted')).toBeNull();
    expect(row('u-color').querySelector('.clipboard-row-icon .clipboard-row-color-swatch')).toBeTruthy();
    expect(row('u-gmail').querySelector('.clipboard-row-icon-email img.clipboard-email-img')?.getAttribute('width')).toBe('22');
    expect(row('u-icloud').querySelector('.clipboard-row-icon-email img.clipboard-email-img')?.getAttribute('width')).toBe('22');
    // Unpreviewable existing image falls back to bare image placeholder, never trash.
    expect(row('u-corrupt-img').querySelector('.clipboard-row-icon[data-file-icon="image-fallback"]')).toBeTruthy();
    expect(row('u-corrupt-img').querySelector('.clipboard-row-icon-missing')).toBeNull();
    // >99 files clamps count badge to 99+ and sets compact typography inside the 22x22 square badge.
    const manyBadge = row('u-many-files').querySelector('.clipboard-file-count-badge');
    expect(manyBadge?.textContent).toBe('99+');
    expect(manyBadge?.getAttribute('data-compact')).toBe('true');
  });

  it('renders single image files as 44x44 cover thumbnails with middle truncation, marks vector SVG thumbs, and falls back to tinted image placeholder on decode error', async () => {
    const fileIcon = 'data:image/png;base64,aWNvbg==';
    const longImageName = 'synthetic-long-vector-graphic-2026.svg';
    const longPdfName = '2026-Q4-Financial-Summary-Report-Final.pdf';
    records = [
      { ...records[0], id: 'first', kind: 'files', text: longImageName },
      { ...records[0], id: 'second', kind: 'files', text: longPdfName },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_files') {
        const { recordId } = args as { recordId: string };
        if (recordId === 'first') {
          return {
            entries: [{ path: `/Users/demo/Pictures/${longImageName}`, name: longImageName, exists: true, isDir: false, isImage: true, iconDataUrl: null }],
            totalCount: 1,
            hasFiles: true,
            hasFolders: false,
          };
        }
        return {
          entries: [{ path: `/Users/demo/Documents/${longPdfName}`, name: longPdfName, exists: true, isDir: false, isImage: false, iconDataUrl: null }],
          totalCount: 1,
          hasFiles: true,
          hasFolders: false,
          stackIcons: [{ isDir: false, exists: true, iconDataUrl: fileIcon }],
        };
      }
      return original(name, args);
    });
    await mount('clipboard');
    const thumb = await waitFor(() => {
      const el = row('first').querySelector<HTMLImageElement>('.clipboard-file-thumb img');
      expect(el).toBeTruthy();
      return el!;
    });
    expect(thumb.getAttribute('src')).toBe('nami-media://localhost/image/first?w=44&h=44&fit=cover&trim=1');
    expect(row('first').querySelector('.clipboard-file-thumb')?.getAttribute('data-vector')).toBe('true');
    expect(row('first').querySelector('.clipboard-file-name')?.textContent).toBe(longImageName);
    expect(row('first').querySelector('.clipboard-row-truncate-end')?.textContent).toContain('.svg');
    expect(row('first').querySelector('.clipboard-file-path-dir')).toBeNull();
    expect(row('second').querySelector('.clipboard-file-name')?.textContent).toBe(longPdfName);
    expect(row('second').querySelector('.clipboard-row-truncate-end')?.textContent).toContain('.pdf');
    expect(calls('clipboard_image')).toHaveLength(0);
    fireEvent.error(thumb);
    await waitFor(() => expect(row('first').querySelector('.clipboard-row-icon[data-file-icon="image-fallback"]')).not.toBeNull());
    expect(row('first').querySelector('.clipboard-row-icon-missing')).toBeNull();
    expect(row('first').querySelector('.clipboard-file-thumb')).toBeNull();
    expect(row('first').querySelector('.clipboard-file-name')?.textContent).toBe(longImageName);
    expect(row('first').querySelector('.clipboard-file')?.getAttribute('title')).toBeNull();
    expect(row('first').querySelectorAll('[title]')).toHaveLength(0);
  });

  it('keeps multiple images as a single-line file summary and reuses count badges/thumbnails in collapsed noted rows with one IPC call', async () => {
    records = [
      { ...records[0], id: 'first', kind: 'files', title: 'Media note', text: 'a.png\nb.png' },
      { ...records[0], id: 'noted-svg', kind: 'files', title: 'Proton logo', text: 'proton.svg' },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name !== 'clipboard_files') return original(name, args);
      const { recordId } = args as { recordId: string };
      if (recordId === 'noted-svg') {
        return {
          entries: [{ path: '/synthetic/proton.svg', name: 'proton.svg', exists: true, isDir: false, isImage: true, iconDataUrl: null }],
          totalCount: 1,
          hasFiles: true,
          hasFolders: false,
        };
      }
      return {
        entries: ['a.png', 'b.png'].map((entryName) => ({ path: `/synthetic/${entryName}`, name: entryName, exists: true, isDir: false, isImage: true, iconDataUrl: null })),
        totalCount: 2,
        hasFiles: true,
        hasFolders: false,
      };
    });
    await mount('clipboard');
    // Collapsed noted multi-file row reuses count badge instead of a generic folder icon, without mounting hidden content.
    await waitFor(() => {
      const collapsedMultiTitle = row('first').querySelector('.clipboard-record-title');
      expect(collapsedMultiTitle?.querySelector('.clipboard-file-count-slot[data-file-icon="files"] .clipboard-file-count-badge')?.textContent).toBe('2');
    });
    const collapsedMultiTitle = row('first').querySelector('.clipboard-record-title')!;
    expect(collapsedMultiTitle.querySelector('[data-icon-kind="files"]')).toBeNull();
    expect(row('first').querySelector('.clipboard-record-content')).toBeNull();
    // Collapsed noted single-image row reuses the vector thumbnail and shares failure fallback.
    const collapsedSvgTitle = row('noted-svg').querySelector('.clipboard-record-title')!;
    const collapsedSvgThumb = await waitFor(() => {
      const el = collapsedSvgTitle.querySelector<HTMLImageElement>('.clipboard-file-thumb[data-vector="true"] img');
      expect(el).toBeTruthy();
      return el!;
    });
    expect(calls('clipboard_files')).toHaveLength(2);
    fireEvent.error(collapsedSvgThumb);
    await waitFor(() => expect(collapsedSvgTitle.querySelector('.clipboard-row-icon[data-file-icon="image-fallback"]')).not.toBeNull());
    expect(row('noted-svg').querySelector('.clipboard-file-thumb')).toBeNull();

    fireEvent.mouseEnter(row('first'));
    expect(row('first').querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('true');
    expect(row('first').querySelectorAll('.clipboard-file')).toHaveLength(1);
    expect(row('first').querySelector('.clipboard-record-title .clipboard-file-count-slot[data-file-icon="files"] .clipboard-file-count-badge')?.textContent).toBe('2');
    expect(row('first').querySelectorAll('.clipboard-file-count-badge')).toHaveLength(1);
    expect(row('first').querySelector('.clipboard-file-name')?.textContent).toBe('a.png, b.png');
    expect(calls('clipboard_files')).toHaveLength(2);
    expect(calls('clipboard_image')).toHaveLength(0);
    expect(calls('clipboard_record_detail')).toHaveLength(0);
  });

  it('renders plain file icons instead of thumbnails or image-fallback badges when imageFilePreview is disabled and refreshes live on toggle', async () => {
    const fileIcon = 'data:image/png;base64,aWNvbg==';
    records = [
      { ...records[0], id: 'single-png', kind: 'files', text: 'photo.png' },
      { ...records[0], id: 'corrupt-png', kind: 'files', text: 'broken.png' },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_files') {
        const { recordId } = args as { recordId: string };
        const enabled = bridge.snapshot.clipboardControls.smartViews?.imageFilePreview !== false
          && bridge.snapshot.clipboardControls.smartViews?.imagesColors !== false;
        if (recordId === 'single-png') {
          return {
            entries: [{ path: '/tmp/photo.png', name: 'photo.png', exists: true, isDir: false, isImage: true, previewable: enabled ? true : undefined, iconDataUrl: null }],
            totalCount: 1,
            hasFiles: true,
            hasFolders: false,
            ...(enabled ? {} : { stackIcons: [{ isDir: false, exists: true, iconDataUrl: fileIcon }] }),
          };
        }
        return {
          entries: [{ path: '/tmp/broken.png', name: 'broken.png', exists: true, isDir: false, isImage: true, previewable: enabled ? false : undefined, iconDataUrl: null }],
          totalCount: 1,
          hasFiles: true,
          hasFolders: false,
          ...(enabled ? {} : { stackIcons: [{ isDir: false, exists: true, iconDataUrl: fileIcon }] }),
        };
      }
      return original(name, args);
    });

    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, imageFilePreview: false };
    await mount('clipboard');
    await waitFor(() => expect(row('single-png').querySelector('.clipboard-file-icon-single img')).toBeTruthy());
    expect(row('single-png').querySelector('.clipboard-file-thumb')).toBeNull();
    expect(row('single-png').querySelector<HTMLImageElement>('.clipboard-file-icon-single img')?.getAttribute('src')).toBe(fileIcon);
    expect(row('corrupt-png').querySelector('.clipboard-file-icon-single img')).toBeTruthy();
    expect(row('corrupt-png').querySelector('.clipboard-row-icon[data-file-icon="image-fallback"]')).toBeNull();

    // Hot-enabling imageFilePreview switches back to thumbnail and image-fallback immediately.
    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, imageFilePreview: true };
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    await waitFor(() => expect(row('single-png').querySelector('.clipboard-file-thumb img')).toBeTruthy());
    await waitFor(() => expect(row('corrupt-png').querySelector('.clipboard-row-icon[data-file-icon="image-fallback"]')).toBeTruthy());
  });

  it('does not request offscreen media, ignores late responses after unmount and disconnects observers', async () => {
    records = [{ ...records[0], kind: 'files' }];
    let intersect: IntersectionObserverCallback | undefined;
    const disconnect = vi.fn();
    const previousObserver = globalThis.IntersectionObserver;
    vi.stubGlobal('IntersectionObserver', class {
      constructor(callback: IntersectionObserverCallback) { intersect = callback; }
      observe() {} disconnect = disconnect;
    });
    try {
      const view = await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(1));
      expect(calls('clipboard_files')).toHaveLength(0);
      let finish!: (entries: unknown[]) => void;
      const original = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name: string, args?: unknown) => name === 'clipboard_files' ? new Promise((resolve) => { finish = resolve; }) : original(name, args));
      act(() => intersect?.([{ isIntersecting: true }] as IntersectionObserverEntry[], {} as IntersectionObserver));
      await waitFor(() => expect(calls('clipboard_files')).toHaveLength(1));
      view.unmount();
      await act(async () => finish([]));
      expect(disconnect).toHaveBeenCalled();
    } finally { vi.stubGlobal('IntersectionObserver', previousObserver); }
  });

  it('streams Retina-sized previews over nami-media without JSON IPC and caps pixel work', async () => {
    const previousWidth = window.innerWidth, previousScale = window.devicePixelRatio;
    records = [{ ...records[0], id: 'retina-image', kind: 'image', text: '' }];
    Object.defineProperties(window, { innerWidth: { configurable: true, value: 420 }, devicePixelRatio: { configurable: true, value: 2 } });
    try {
      const view = await mount('clipboard');
      const image = await screen.findByRole('img', { name: 'Image' });
      expect(image.getAttribute('src')).toBe('nami-media://localhost/image/retina-image?w=1024&h=100');
      expect(image.getAttribute('decoding')).toBe('async');
      expect(calls('clipboard_image')).toHaveLength(0);

      Object.defineProperty(window, 'innerWidth', { value: 600 });
      fireEvent(window, new Event('resize'));
      await waitFor(() => expect(image.getAttribute('src')).toBe('nami-media://localhost/image/retina-image?w=1280&h=100'));

      Object.defineProperty(window, 'innerWidth', { value: 10000 });
      fireEvent(window, new Event('resize'));
      await waitFor(() => expect(image.getAttribute('src')).toBe('nami-media://localhost/image/retina-image?w=2048&h=100'));

      view.unmount();
      fireEvent(window, new Event('resize'));
      expect(calls('clipboard_image')).toHaveLength(0);
    } finally {
      Object.defineProperties(window, { innerWidth: { configurable: true, value: previousWidth }, devicePixelRatio: { configurable: true, value: previousScale } });
    }
  });

  it('upgrades only intersecting images and keeps the existing image URL when reentering at the same size', async () => {
    records = [{ ...records[0], id: 'visible-image', kind: 'image', text: '' }];
    const previousObserver = globalThis.IntersectionObserver, previousWidth = window.innerWidth;
    let intersect!: IntersectionObserverCallback;
    const disconnect = vi.fn();
    vi.stubGlobal('IntersectionObserver', class {
      constructor(callback: IntersectionObserverCallback) { intersect = callback; }
      observe() {} disconnect = disconnect;
    });
    const enter = (value: boolean) => act(() => intersect([{ isIntersecting: value }] as IntersectionObserverEntry[], {} as IntersectionObserver));
    try {
      const view = await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(1));
      expect(screen.queryByRole('img', { name: 'Image' })).toBeNull();
      enter(true);
      const img = await screen.findByRole('img', { name: 'Image' });
      expect(img.getAttribute('src')).toBe('nami-media://localhost/image/visible-image?w=1024&h=50');
      enter(false);
      Object.defineProperty(window, 'innerWidth', { configurable: true, value: 1500 });
      fireEvent(window, new Event('resize'));
      expect(img.getAttribute('src')).toBe('nami-media://localhost/image/visible-image?w=1024&h=50');
      enter(true);
      await waitFor(() => expect(img.getAttribute('src')).toBe('nami-media://localhost/image/visible-image?w=1536&h=50'));
      enter(false); enter(true);
      await act(async () => {});
      expect(img.getAttribute('src')).toBe('nami-media://localhost/image/visible-image?w=1536&h=50');
      view.unmount();
      expect(disconnect).toHaveBeenCalled();
    } finally {
      vi.stubGlobal('IntersectionObserver', previousObserver);
      Object.defineProperty(window, 'innerWidth', { configurable: true, value: previousWidth });
    }
  });

  it('does not load image previews while hidden and hibernates image DOM after prolonged hiding', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      records = [{ ...records[0], id: 'hidden-image', kind: 'image', text: '' }];
      const original = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
        if (name === 'app_snapshot') {
          const snap = await original(name, args) as typeof bridge.snapshot;
          return { ...snap, window: { ...snap.window, clipboardVisible: false, clipboardExtent: 0 } };
        }
        return original(name, args);
      });
      await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(1));
      expect(screen.queryByRole('img', { name: 'Image' })).toBeNull();
      expect(document.querySelector('.clipboard-image-preview .activity-beam')).toBeNull();

      await windowState({ clipboardVisible: true });
      const image = await screen.findByRole('img', { name: 'Image' });
      expect(image.getAttribute('src')).toBe('nami-media://localhost/image/hidden-image?w=1024&h=50');

      // Hiding briefly keeps the decoded image mounted for instant reopen.
      await windowState({ clipboardVisible: false });
      act(() => { vi.advanceTimersByTime(1_000); });
      expect(screen.queryByRole('img', { name: 'Image' })).not.toBeNull();

      // Prolonged idle hiding releases the image node without mounting an animated placeholder.
      act(() => { vi.advanceTimersByTime(2_500); });
      await waitFor(() => expect(screen.queryByRole('img', { name: 'Image' })).toBeNull());
      expect(document.querySelector('.clipboard-image-preview .activity-beam')).toBeNull();

      // Reopening restores the preview immediately.
      await windowState({ clipboardVisible: true });
      await screen.findByRole('img', { name: 'Image' });
    } finally {
      vi.useRealTimers();
    }
  });

  it('does not fall back to mounting all hidden cached rows when filtered results shrink below the virtualize threshold', async () => {
    const clientHeight = vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
    const scrollHeight = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(2880);
    try {
      records = Array.from({ length: 40 }, (_, index) => ({
        ...records[0],
        id: `bulk-${index}`,
        text: `Bulk record ${index}`,
        date: new Date(Date.UTC(2026, 3, 10, 12, 0, 40 - index)).toISOString(),
        isFavorite: index < 2,
        isPinned: false,
      }));
      await mount('clipboard');
      await waitFor(() => {
        const items = document.querySelector('.clipboard-panel .history-items');
        expect(items?.getAttribute('data-virtualized')).toBe('true');
      });

      // Switch to Favorites (2 matching records <= 24) while 40 records remain cached in retainedRecords.
      selectFooterFilter('bookmark:bm-1');
      await waitFor(() => {
        const mountedRows = document.querySelectorAll('.clipboard-panel .history-row');
        expect(mountedRows).toHaveLength(2);
      });
    } finally {
      clientHeight.mockRestore();
      scrollHeight.mockRestore();
    }
  });

  describe('hidden page reclamation', () => {
    async function open() {
      const hook = renderHook(({ active, kind }) => useClipboard(true, '', null, undefined, kind, '', active),
        { initialProps: { active: true, kind: null as ClipboardKind | null } });
      await act(async () => {});
      return hook;
    }
    const advance = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });
    const batch = (offset: number): ClipboardPage => ({
      records: records.slice(offset, offset + 50), cursor: offset ? null : cursor,
      hasMore: !offset, totalRecords: records.length,
    });
    beforeEach(() => {
      vi.useFakeTimers();
      records = Array.from({ length: 100 }, (_, i) => ({ ...records[0], id: `synthetic-${i}` }));
      queryHandler = async (request) => batch(request.cursor ? 50 : 0);
    });
    afterEach(() => { vi.useRealTimers(); });

    it('ignores a late append after hibernation and releases the cursor for reuse', async () => {
      const hook = await open();
      expect(hook.result.current.page.records).toHaveLength(50);
      let finish!: (page: ClipboardPage) => void;
      queryHandler = () => new Promise((resolve) => { finish = resolve; });
      act(() => { void hook.result.current.loadMore(); });
      hook.rerender({ active: false, kind: null });
      advance(3_000);
      await act(async () => finish(batch(50)));
      expect(hook.result.current.page.records).toHaveLength(50);
      expect(hook.result.current.retainedRecords).toHaveLength(50);
      queryHandler = async (request) => batch(request.cursor ? 50 : 0);
      await act(async () => hook.result.current.loadMore());
      expect(calls('clipboard_query')).toHaveLength(2);
      hook.rerender({ active: true, kind: null });
      await act(async () => hook.result.current.loadMore());
      expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ cursor });
      expect(hook.result.current.page.records).toHaveLength(100);
    });

    it('publishes cache-only eviction to React while still hidden', async () => {
      records[0].kind = 'image';
      queryHandler = async ({ kind }) => kind ? page('', false, kind) : batch(0);
      const hook = await open();
      hook.rerender({ active: true, kind: 'image' });
      await act(async () => {});
      expect(hook.result.current.page.records).toHaveLength(1);
      hook.rerender({ active: false, kind: 'image' });
      advance(2_999);
      expect(hook.result.current.retainedRecords).toHaveLength(50);
      advance(1);
      expect(hook.result.current.retainedRecords.map(({ id }) => id)).toEqual(['synthetic-0']);
      expect(calls('clipboard_query')).toHaveLength(2);
    });

    it('keeps a deep page on quick reopen but requires a valid first-page cursor after trimming', async () => {
      const hook = await open();
      await act(async () => hook.result.current.loadMore());
      const deep = hook.result.current.page;
      hook.rerender({ active: false, kind: null });
      advance(2_999);
      hook.rerender({ active: true, kind: null });
      advance(1);
      expect(hook.result.current.page).toBe(deep);
      expect(deep.records).toHaveLength(100);
      expect(calls('clipboard_query')).toHaveLength(2);
      hook.rerender({ active: false, kind: null });
      advance(3_000);
      expect(hook.result.current.page.records).toHaveLength(50);
      queryHandler = async () => { throw new Error('storage_unavailable'); };
      hook.rerender({ active: true, kind: null });
      await act(async () => {});
      expect(hook.result.current.error).toBe(true);
      await act(async () => hook.result.current.loadMore());
      expect(calls('clipboard_query')).toHaveLength(3);
      const freshCursor = { ...cursor, sequence: 300 };
      queryHandler = async (request) => request.cursor ? batch(50) : { ...batch(0), cursor: freshCursor };
      await act(async () => hook.result.current.refresh());
      await act(async () => hook.result.current.loadMore());
      expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ cursor: freshCursor });
      expect(hook.result.current.page.records).toHaveLength(100);
      expect(hook.result.current.error).toBe(false);
    });

    it('consumes hidden changes when the initial subscription becomes ready after reopen', async () => {
      const listen = bridge.listen.getMockImplementation()!;
      let subscribed!: () => void;
      bridge.listen.mockImplementation(async (name, callback) => {
        if (name === 'clipboard_capture_error') await new Promise<void>((resolve) => { subscribed = resolve; });
        return listen(name, callback);
      });
      const hook = await open();
      hook.rerender({ active: false, kind: null });
      advance(3_000);
      await emit('clipboard_changed', 1);
      hook.rerender({ active: true, kind: null });
      await act(async () => subscribed());
      expect(calls('clipboard_query')).toHaveLength(1);
      expect(hook.result.current.page.records).toHaveLength(50);
      expect(hook.result.current.loading).toBe(false);
      expect(hook.result.current.displayReady).toBe(true);
    });

    it.each([false, true])('refreshes once after a pending local write settles on reopen (failed=%s)', async (failed) => {
      const invoke = bridge.invoke.getMockImplementation()!;
      let finishWrite!: () => void;
      bridge.invoke.mockImplementation(async (name, args) => {
        if (name === 'clipboard_record_update') {
          await new Promise<void>((resolve) => { finishWrite = resolve; });
          if (failed) throw new Error('storage_unavailable');
        }
        return invoke(name, args);
      });
      const hook = await open();
      act(() => { void hook.result.current.update('synthetic-0', 'favorite'); });
      hook.rerender({ active: false, kind: null });
      advance(20_000);
      await emit('clipboard_changed', 1);
      hook.rerender({ active: true, kind: null });
      expect(hook.result.current.displayReady).toBe(false);
      expect(calls('clipboard_query')).toHaveLength(1);
      await act(async () => finishWrite());
      expect(calls('clipboard_query')).toHaveLength(2);
      expect(hook.result.current.page.records[0].isFavorite).toBe(!failed);
      expect(hook.result.current.error).toBe(failed);
      expect(hook.result.current.displayReady).toBe(true);
    });

    it('keeps a write rejected while hidden through the reopen query until the next explicit write', async () => {
      const hook = await open();
      let rejectWrite!: (error: Error) => void;
      bridge.invoke.mockImplementationOnce(() => new Promise((_, reject) => { rejectWrite = reject; }));
      await act(async () => { void hook.result.current.update('synthetic-0', 'favorite'); });
      hook.rerender({ active: false, kind: null });
      advance(20_000);
      await emit('clipboard_changed', 1);
      await act(async () => rejectWrite(new Error('storage_unavailable')));
      expect(hook.result.current.error).toBe(true);
      expect(calls('clipboard_query')).toHaveLength(1);

      hook.rerender({ active: true, kind: null });
      await act(async () => {});
      expect(calls('clipboard_query')).toHaveLength(2);
      expect(hook.result.current.displayReady).toBe(true);
      expect(hook.result.current.error).toBe(true);
      await act(async () => hook.result.current.update('synthetic-1', 'favorite'));
      expect(hook.result.current.error).toBe(false);
      expect(hook.result.current.page.records.slice(0, 2).map((record) => record.isFavorite)).toEqual([false, true]);
      expect(calls('clipboard_record_update').map(([, args]) => args)).toEqual([
        { recordId: 'synthetic-0', action: 'favorite' }, { recordId: 'synthetic-1', action: 'favorite' },
      ]);
    });

    it.each(['initial', 'refresh'])('restarts an unfinished %s query once on reopen', async (phase) => {
      let finish!: (page: ClipboardPage) => void;
      let fail!: (error: Error) => void;
      const pending = () => new Promise<ClipboardPage>((resolve, reject) => { finish = resolve; fail = reject; });
      if (phase === 'initial') queryHandler = pending;
      const hook = await open();
      if (phase === 'refresh') {
        queryHandler = pending;
        act(() => hook.result.current.refresh());
      }
      const queried = calls('clipboard_query').length;
      hook.rerender({ active: false, kind: null });
      if (phase === 'refresh') await emit('clipboard_changed', 1);
      advance(20_000);
      expect(hook.result.current.loading).toBe(false);
      if (phase === 'refresh') {
        await emit('clipboard_changed', 2);
        await act(async () => hook.result.current.refreshDeferred());
      }
      expect(calls('clipboard_query')).toHaveLength(queried);
      const late = phase === 'initial' ? () => finish(batch(0)) : () => fail(new Error('stale'));
      let finishNew!: (page: ClipboardPage) => void;
      queryHandler = () => new Promise((resolve) => { finishNew = resolve; });
      hook.rerender({ active: true, kind: null });
      expect(calls('clipboard_query')).toHaveLength(queried + 1);
      await act(async () => late());
      expect(hook.result.current.loading).toBe(true);
      expect(hook.result.current.error).toBe(false);
      if (phase === 'initial') expect(hook.result.current.page.records).toHaveLength(0);
      await act(async () => finishNew({ ...batch(0), records: [records[99]] }));
      expect(hook.result.current.page.records.map(({ id }) => id)).toEqual(['synthetic-99']);
      expect(hook.result.current.loading).toBe(false);
    });
  });

  it('defers clipboard_changed requeries while hidden and refreshes immediately on reopen', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'app_snapshot') {
        const snap = await original(name, args) as typeof bridge.snapshot;
        return { ...snap, window: { ...snap.window, clipboardVisible: false, clipboardExtent: 0 } };
      }
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(calls('clipboard_query')).toHaveLength(1));

    records = [{ ...records[0], id: 'bg-new', text: 'Copied in background' }, ...records];
    await emit('clipboard_changed', 2);
    await emit('clipboard_changed', 3);
    await act(async () => {});
    expect(calls('clipboard_query')).toHaveLength(1);

    await windowState({ clipboardVisible: true });
    await waitFor(() => expect(calls('clipboard_query')).toHaveLength(2));
    await screen.findByText('Copied in background');
  });

  it('keeps a rejected activation silent without adding a global error or floating caption', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_use') throw new Error('clipboard_write');
      return original(name, args);
    });
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    await act(async () => { fireEvent.click(row('first').querySelector('.history-row-select')!); });
    expect(document.querySelector('.record-feedback')).toBeNull();
    expect(document.querySelector('.global-error')).toBeNull();
  });

  it('declines clipboard activation on unsupported platforms', async () => {
    bridge.snapshot.capabilities.clipboardWrite = false;
    bridge.snapshot.capabilities.autoPaste = false;
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(within(row('first')).queryByRole('button', { name: 'Copy' })).toBeNull();
    const firstButton = within(row('first')).getByRole('button', { name: 'Clipboard: Saved text' }) as HTMLButtonElement;
    expect(firstButton.disabled).toBe(false);
    firstButton.focus();
    fireEvent.keyDown(firstButton, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(row('pinned').querySelector('button'));
    fireEvent.click(firstButton);
    fireEvent.keyDown(firstButton, { key: 'Enter' });
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('shows capture and storage failures, recovers on a new event, and cleans listeners', async () => {
    const result = await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    await emit('clipboard_capture_error', 'storage_unavailable');
    expect(screen.getByRole('alert')).toBeTruthy();
    await emit('clipboard_changed', 2);
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    queryHandler = async () => { throw new Error('storage_unavailable'); };
    await emit('clipboard_changed', 3);
    await waitFor(() => expect(screen.getByRole('alert')).toBeTruthy());
    result.unmount();
    expect(bridge.listeners.get('clipboard_changed')?.size).toBe(0);
    expect(bridge.listeners.get('clipboard_capture_error')?.size).toBe(0);
  });

  it.each([
    ['Text', 'text', 'No text clipboard records yet', false],
    ['Image', 'image', 'No image clipboard records yet', false],
    ['File', 'files', 'No file clipboard records yet', false],
    ['Link', 'link', 'No link clipboard records yet', false],
    ['Email', 'email', 'No email clipboard records yet', false],
    ['Color', 'color', 'No color clipboard records yet', false],
    ['Image', 'image', 'No image clipboard records yet', true],
  ] as const)('explains an empty %s filter (%s, %s, capture=%s) without showing a clear-filter button', async (_label, kind, message, capture) => {
    records = [{ ...records[0], kind: kind === 'text' ? 'files' : 'text' }];
    bridge.snapshot.clipboardCaptureEnabled = capture;
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    selectFooterFilter(kind);
    await screen.findByText(message);
    expect(screen.queryByRole('button', { name: 'Open settings' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Clear filter' })).toBeNull();
    expect(document.querySelector('.clipboard-empty button')).toBeNull();
    selectFooterFilter('all');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    expect(filterTrigger().dataset.filter).toBe('all');
    expect(screen.queryByText(message)).toBeNull();
  });

  it('does not show a retired automatic-indexing hint when image text is missing', async () => {
    await mount('clipboard');
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search clipboard' }), { target: { value: 'Missing OCR phrase' } });
    expect(await screen.findByText('No matching clipboard records')).toBeTruthy();
    expect(screen.queryByText(/Automatic image indexing is off/)).toBeNull();
    expect(document.querySelector('.clipboard-empty button')).toBeNull();
  });

  it('omits the clear-filter button when a kind filter has no search matches and preserves the search on footer toggle', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole('searchbox', { name: 'Search clipboard' });
    fireEvent.change(search, { target: { value: 'Saved' } });
    await waitFor(() => expect(listRows()).toHaveLength(1));
    selectFooterFilter('image');
    await screen.findByText('No matching clipboard records');
    expect(screen.queryByRole('button', { name: 'Clear filter' })).toBeNull();
    expect(document.querySelector('.clipboard-empty button')).toBeNull();
    selectFooterFilter('all');
    await waitFor(() => expect(row('first')).toBeTruthy());
    expect(search).toHaveProperty('value', 'Saved');
    expect(filterTrigger().dataset.filter).toBe('all');
  });

  it('directs an empty paused history to the menu bar instead of settings', async () => {
    bridge.snapshot.clipboardCaptureEnabled = false;
    records = []; await mount('clipboard');
    await screen.findByText('Clipboard recording is paused. Resume below, or from the menu bar or Settings');
    expect(screen.queryByRole('button', { name: 'Open settings' })).toBeNull();
  });

  it('keeps missing saved resources silent when the restore command rejects before writing', async () => {
    let failure = 'clipboard_image_missing';
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_use') throw failure;
      return original(name, args);
    });
    const user = userEvent.setup(); await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    await user.click(row('first').querySelector('.history-row-select')!);
    expect(document.querySelector('.record-feedback')).toBeNull();
    failure = 'clipboard_file_missing';
    await user.click(row('first').querySelector('.history-row-select')!);
    expect(document.querySelector('.record-feedback')).toBeNull();
  });

  it('releases a failed refresh so the same query can still load its next page', async () => {
    queryHandler = async (request) => request.cursor ? { ...page(), records: [{ ...records[0], id: 'second' }] } : { ...page(), cursor, hasMore: true };
    const user = userEvent.setup(); await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const successful = queryHandler;
    queryHandler = async () => { throw new Error('storage_unavailable'); };
    await emit('clipboard_changed', 1);
    await waitFor(() => expect(screen.getByRole('alert')).toBeTruthy());
    queryHandler = successful;
    scrollNearEnd();
    await waitFor(() => expect(listRows()).toHaveLength(3));
    expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ cursor });
  });

  it('keeps a failed favorite visible on reopen and makes Retry query without repeating the write', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    const user = userEvent.setup();
    await mount('clipboard');
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_record_update') throw new Error('storage_unavailable');
      return invoke(name, args);
    });
    clickRowMenu('first', 'Tag');
    expect(await screen.findByRole('alert')).toBeTruthy();
    await windowState({ clipboardVisible: false, clipboardExtent: 0, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await emit('clipboard_changed', 1);
    await windowState({ clipboardVisible: true, clipboardExtent: bridge.snapshot.window.clipboardWidth, recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });

    const first = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    expect(document.activeElement).toBe(first);
    expect(calls('clipboard_query')).toHaveLength(2);
    const retry = within(screen.getByRole('alert')).getByRole('button', { name: 'Retry' });
    const quickPaste = () => fireEvent.keyDown(first, { key: '2', code: 'Digit2', metaKey: true });
    quickPaste();
    expect(calls('clipboard_record_use')).toHaveLength(0);
    await user.click(retry);
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    expect(calls('clipboard_query')).toHaveLength(3);
    expect(calls('clipboard_record_update')).toHaveLength(1);
    expect(first.getAttribute('aria-description')).toBeNull();
    act(() => first.focus());
    quickPaste();
    await waitFor(() => expect(calls('clipboard_record_use').map(([, args]) => args)).toEqual([{ recordId: 'first', action: 'paste' }]));
  });

  it('keeps a failed write retryable when a silent search also fails', async () => {
    const hook = renderHook(() => useClipboard(true, 'Saved', null));
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(1));
    bridge.invoke.mockRejectedValueOnce(new Error('storage_unavailable'));
    await act(async () => hook.result.current.update('first', 'favorite'));
    queryHandler = async () => { throw new Error('clipboard_search_too_broad'); };
    await emit('clipboard_changed', 1);
    expect(hook.result.current.error).toBe(true);
    expect(hook.result.current.searchError).toBeNull();
    await act(async () => hook.result.current.refresh());
    expect(hook.result.current.searchError).toBe('tooBroad');
    expect(calls('clipboard_record_update')).toHaveLength(1);
  });

  it('clears capture errors after a successful retry and preserves them when retry fails', async () => {
    const user = userEvent.setup(); await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    await emit('clipboard_capture_error', 'storage_unavailable');
    queryHandler = async () => { throw new Error('storage_unavailable'); };
    await user.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.queryByRole('progressbar')).toBeNull());
    expect(screen.getByRole('alert')).toBeTruthy();
    queryHandler = undefined;
    await user.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });

  it('rejects a previous connection result across StrictMode cleanup and reconnect', async () => {
    let finishOld: (value: ClipboardPage) => void = () => {};
    let requests = 0;
    queryHandler = async () => ++requests === 1 ? new Promise((resolve) => { finishOld = resolve; }) : { ...page(), records: [{ ...records[0], id: 'new-connection' }] };
    const hook = renderHook(({ native }) => useClipboard(native, '', null), { initialProps: { native: true }, wrapper: StrictMode });
    await waitFor(() => expect(requests).toBe(1));
    hook.rerender({ native: false });
    hook.rerender({ native: true });
    await waitFor(() => expect(hook.result.current.page.records[0]?.id).toBe('new-connection'));
    await act(async () => finishOld(page()));
    expect(hook.result.current.page.records[0]?.id).toBe('new-connection');
    expect(bridge.listeners.get('clipboard_changed')?.size).toBe(1);
    hook.unmount();
    expect(bridge.listeners.get('clipboard_changed')?.size).toBe(0);
  });

  it.each([false, true])('hides on Escape from the window or search input even when pinned=%s', async (pinned) => {
    bridge.snapshot.window.clipboardPinned = pinned;
    const mounted = await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    const focused = document.activeElement!;
    expect(fireEvent.keyDown(focused, { key: 'w', code: 'KeyW', metaKey: true })).toBe(false);
    expect(document.activeElement).toBe(focused);
    expect(calls('window_hide')).toHaveLength(0);
    fireEvent.keyDown(window, { key: 'Escape', isComposing: true });
    expect(calls('window_hide')).toHaveLength(0);
    fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(calls('window_hide')).toHaveLength(1);
    expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'clipboard' });
    const search = screen.getByRole('searchbox'); search.focus();
    fireEvent.keyDown(search, { key: 'Escape' });
    expect(calls('window_hide')).toHaveLength(2);
    mounted.unmount();
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(calls('window_hide')).toHaveLength(2);
  });

  it('blurs search into the list on arrows and never returns focus to search on ArrowUp', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    await mount('clipboard'); await waitFor(() => expect(listRows()).toHaveLength(2));
    const search = screen.getByRole('searchbox');
    const first = row('first').querySelector('.history-row-select')!;
    const pinned = row('pinned').querySelector('.history-row-select')!;
    // Opening starts on the first unpinned record; the search field is one Command-F away.
    expect(document.activeElement).toBe(first);
    fireEvent.keyDown(first, { key: 'f', code: 'KeyF', metaKey: true });
    expect(document.activeElement).toBe(search);
    // ArrowDown from search at the last item focuses the current record; ArrowUp moves up into pinned and stops at the top without returning to search.
    fireEvent.keyDown(search, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(first);
    fireEvent.keyDown(first, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(pinned);
    fireEvent.keyDown(pinned, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(pinned);
    fireEvent.keyDown(pinned, { key: 'f', code: 'KeyF', metaKey: true });
    expect(document.activeElement).toBe(search);
    fireEvent.keyDown(search, { key: 'Escape' });
    expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'clipboard' });
  });
});

describe('clipboard open target', () => {
  it('exposes Open Link, Send Email, and Show in Finder in the text context menu for openable records', async () => {
    records = [
      { id: 'link-row', kind: 'text', text: 'https://example.test/docs', date: '2026-11-15T12:00:00Z', isFavorite: false, isPinned: false },
      { id: 'mail-row', kind: 'text', text: 'hello+tag@example.test', date: '2026-11-15T11:59:00Z', isFavorite: false, isPinned: false },
      { id: 'color-row', kind: 'text', text: '#3b82f6', date: '2026-11-15T11:58:30Z', isFavorite: false, isPinned: false },
      { id: 'path-row', kind: 'text', text: '/Users/demo/notes.txt', date: '2026-11-15T11:58:00Z', isFavorite: false, isPinned: false },
      { id: 'missing-path', kind: 'text', text: '/Users/demo/missing.txt', date: '2026-11-15T11:57:00Z', isFavorite: false, isPinned: false },
      { id: 'truncated-plain', kind: 'text', text: `https://example.test/${'a'.repeat(235)}`, date: '2026-11-15T11:56:00Z', isFavorite: false, isPinned: false },
      { id: 'slash-cmd-row', kind: 'text', text: '/learn', date: '2026-11-15T11:55:30Z', isFavorite: false, isPinned: false },
      { id: 'win-path-row', kind: 'text', text: 'C:\\Users\\demo\\Documents\\report.txt', date: '2026-11-15T11:55:15Z', isFavorite: false, isPinned: false },
      { id: 'plain-row', kind: 'text', text: 'Regular clipboard note', date: '2026-11-15T11:55:00Z', isFavorite: false, isPinned: false },
    ];
    const targetKinds: Record<string, 'link' | 'email' | 'file' | null> = {
      'link-row': 'link',
      'mail-row': 'email',
      'path-row': 'file',
      'missing-path': null,
      'truncated-plain': null,
    };
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_open_target') {
        const recordId = (args as { recordId: string }).recordId;
        return targetKinds[recordId] ?? null;
      }
      return original(name, args);
    });
    await mount('clipboard');
    const search = screen.getByRole('searchbox');
    await waitFor(() => expect(row('link-row').hasAttribute('data-keyboard-current')).toBe(true));

    // Command-O from search still opens the active record directly; Command-T stays a silent no-op for link/email/color.
    search.focus();
    fireEvent.keyDown(search, { key: 't', code: 'KeyT', metaKey: true });
    expect(calls('clipboard_record_process')).toHaveLength(0);
    fireEvent.keyDown(search, { key: 'o', code: 'KeyO', metaKey: true });
    expect(calls('clipboard_open_target').at(-1)?.[1]).toMatchObject({ recordId: 'link-row', execute: true });

    const menuLayout = (menu: HTMLElement) => [...menu.querySelectorAll('[role=menuitem], [role=separator]')].map((item) =>
      item.getAttribute('role') === 'separator' ? '/' : [item.querySelector('.record-menu-label')?.textContent, item.querySelector('kbd')?.textContent]);

    // Link text context menu includes Open Link (⌘O) and omits Translate (⌘T).
    fireEvent.contextMenu(row('link-row'));
    const linkMenu = await screen.findByRole('menu');
    expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'link-row', execute: false, fileIndex: undefined });
    expect(menuLayout(linkMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/', ['Open Link', '⌘O'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    fireEvent.click(within(linkMenu).getByRole('menuitem', { name: 'Open Link' }));
    await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toMatchObject({ recordId: 'link-row', execute: true }));

    // Email text context menu includes Send Email (⌘O) with the paper-plane icon, omits Translate (⌘T), and supports Command-O while menu is open.
    fireEvent.contextMenu(row('mail-row'));
    const mailMenu = await screen.findByRole('menu');
    expect(menuLayout(mailMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/', ['Send Email', '⌘O'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    const sendEmailItem = within(mailMenu).getByRole('menuitem', { name: 'Send Email' });
    expect(sendEmailItem.querySelector('svg.lucide-send')).toBeTruthy();
    expect(sendEmailItem.querySelector('svg.lucide-mail')).toBeNull();
    fireEvent.keyDown(document.activeElement!, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toMatchObject({ recordId: 'mail-row', execute: true }));

    // Color text context menu omits both Open and Translate actions; Command-T stays a silent no-op.
    fireEvent.contextMenu(row('color-row'));
    const colorMenu = await screen.findByRole('menu');
    expect(menuLayout(colorMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    fireEvent.pointerDown(document.body);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    for (const id of ['mail-row', 'color-row']) {
      fireEvent.keyDown(row(id).querySelector('.history-row-select')!, { key: 't', code: 'KeyT', metaKey: true });
    }
    expect(calls('clipboard_record_process')).toHaveLength(0);

    // Existing absolute file path text includes Open (⌘O) and omits Translate (⌘T).
    fireEvent.contextMenu(row('path-row'));
    const pathMenu = await screen.findByRole('menu');
    expect(menuLayout(pathMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/', ['Open', '⌘O'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    fireEvent.click(within(pathMenu).getByRole('menuitem', { name: 'Open' }));
    await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toMatchObject({ recordId: 'path-row', execute: true }));

    // Non-existent file path omits both Open and Translate actions.
    fireEvent.contextMenu(row('missing-path'));
    const missingPathMenu = await screen.findByRole('menu');
    expect(menuLayout(missingPathMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    fireEvent.pointerDown(document.body);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());

    // Truncated multi-line/overlong plain URL summary omits Open while keeping Translate (⌘T).
    fireEvent.contextMenu(row('truncated-plain'));
    const truncatedMenu = await screen.findByRole('menu');
    expect(menuLayout(truncatedMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/', ['Translate', '⌘T'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    fireEvent.pointerDown(document.body);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());

    // Slash commands like `/learn` are rejected as paths synchronously: zero probes, keeps Translate (⌘T), omits Open.
    const callsBeforeSlash = calls('clipboard_open_target').length;
    fireEvent.contextMenu(row('slash-cmd-row'));
    const slashMenu = screen.getByRole('menu');
    expect(menuLayout(slashMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/', ['Translate', '⌘T'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    expect(calls('clipboard_open_target')).toHaveLength(callsBeforeSlash);
    fireEvent.pointerDown(document.body);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());

    // Windows-only paths on macOS are rejected synchronously: no filePath icon, zero probes, keeps Translate (⌘T).
    expect(row('win-path-row').querySelector('[data-icon-kind="filePath"]')).toBeNull();
    const callsBeforeWin = calls('clipboard_open_target').length;
    fireEvent.contextMenu(row('win-path-row'));
    const winMenu = screen.getByRole('menu');
    expect(menuLayout(winMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/', ['Translate', '⌘T'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    expect(calls('clipboard_open_target')).toHaveLength(callsBeforeWin);
    fireEvent.pointerDown(document.body);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());

    // Plain prose opens synchronously with zero clipboard_open_target probes and includes Translate (⌘T).
    const callsBeforePlain = calls('clipboard_open_target').length;
    fireEvent.contextMenu(row('plain-row'));
    const plainMenu = screen.getByRole('menu');
    expect(menuLayout(plainMenu)).toEqual([
      ['Paste', '↵'], ['Paste as Plain Text', '⌘↵'], ['Copy', '⌘C'], '/', ['Translate', '⌘T'], '/',
      ['Tag', '⌘D'], ['Pin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    expect(calls('clipboard_open_target')).toHaveLength(callsBeforePlain);
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('scopes plain-text filePath icons to Windows paths when platform is windows', async () => {
    bridge.snapshot.capabilities.platform = 'windows';
    bridge.snapshot.capabilities.primaryModifier = 'control';
    records = [
      { id: 'win-row', kind: 'text', text: 'C:\\Users\\demo\\Documents\\report.txt', date: '2026-11-15T12:00:00Z', isFavorite: false, isPinned: false },
      { id: 'mac-row', kind: 'text', text: '/Users/apple/Work/nami', date: '2026-11-15T11:59:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('win-row')).toBeTruthy());

    expect(row('win-row').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('filePath');
    expect(row('mac-row').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).not.toBe('filePath');
  });

  it('exposes Translate menu and ⌘T only for plain, markdown, and table records', async () => {
    const longJwtSummary = 'eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.' + 'a'.repeat(230);
    const longImageDataSummary = 'data:image/png;base64,' + 'A'.repeat(250);
    const longJsonSummary = '{"error":{"code":"RATE_LIMITED","message":"' + 'Too many requests from this workspace. '.repeat(8);
    const allowedSamples = [
      { id: 'allow-ftp', text: 'ftp://ftp.example.com/pub/release.tar.gz' },
      { id: 'allow-ftps', text: 'ftps://files.example.org/backup' },
      { id: 'allow-instruction', text: 'Select a file from your computer.' },
      { id: 'allow-plain', text: 'Background sync paused because the local index is rebuilding.' },
      { id: 'allow-md', text: '## Release Notes\n\n- **Faster startup** — [Docs](https://example.com).' },
      { id: 'allow-table', text: 'Plan\tPrice\tLimit\nStarter\t$9\t50 GB\nPro\t$29\t500 GB' },
    ];
    const excludedSamples = [
      { id: 'deny-json', text: '{"error":{"message":"Payment declined","retryable":true}}' },
      { id: 'deny-json-long', text: longJsonSummary },
      { id: 'deny-code-html', text: '<div class="banner"><h3>Maintenance Notice</h3></div>' },
      { id: 'deny-code-ts', text: 'export async function fetchProfile(id: string) {\n  return request(`/api/users/${id}`);\n}' },
      { id: 'deny-token-key', text: 'ghp_1234567890abcdef1234567890abcdef1234' },
      { id: 'deny-token-long-jwt', text: longJwtSummary },
      { id: 'deny-token-pem', text: '-----BEGIN RSA PRIVATE KEY-----\n' + 'MIIEowIBAAKCAQEA'.repeat(18) },
      { id: 'deny-image-data', text: longImageDataSummary },
      { id: 'deny-path', text: '/Users/demo/notes.txt' },
      { id: 'deny-time', text: '1700000000' },
      { id: 'deny-number', text: '0xdeadbeef' },
      { id: 'deny-ip', text: '192.168.1.0/24' },
      { id: 'deny-id', text: '550e8400-e29b-41d4-a716-446655440000' },
      { id: 'deny-terminal', text: 'git status --short' },
      { id: 'deny-sql', text: 'SELECT id, title FROM clipboard_records;' },
      { id: 'deny-curl', text: 'curl -X POST https://api.example.test/v1/items -H "Accept: application/json"' },
    ];

    records = [
      ...allowedSamples,
      ...excludedSamples,
    ].map(({ id, text }, idx) => ({
      id,
      kind: 'text' as const,
      text,
      date: `2026-11-15T12:${String(59 - idx).padStart(2, '0')}:00Z`,
      isFavorite: false,
      isPinned: false,
    }));

    await mount('clipboard');
    await waitFor(() => expect(row('allow-plain')).toBeTruthy());

    for (const { id } of allowedSamples) {
      fireEvent.contextMenu(row(id));
      const menu = await screen.findByRole('menu');
      expect(within(menu).queryByRole('menuitem', { name: 'Translate' }), id).toBeTruthy();
      fireEvent.pointerDown(document.body);
      await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());

      const btn = row(id).querySelector<HTMLButtonElement>('.history-row-select')!;
      fireEvent.focus(btn);
      fireEvent.keyDown(btn, { key: 't', code: 'KeyT', metaKey: true });
      await waitFor(() => expect(calls('clipboard_record_process').at(-1)?.[1]).toEqual({ recordId: id, action: 'translate' }));
    }

    const callsBeforeExcluded = calls('clipboard_record_process').length;
    for (const { id } of excludedSamples) {
      fireEvent.contextMenu(row(id));
      const menu = await screen.findByRole('menu');
      expect(within(menu).queryByRole('menuitem', { name: 'Translate' }), id).toBeNull();
      fireEvent.pointerDown(document.body);
      await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());

      const btn = row(id).querySelector<HTMLButtonElement>('.history-row-select')!;
      fireEvent.focus(btn);
      fireEvent.keyDown(btn, { key: 't', code: 'KeyT', metaKey: true });
    }
    expect(calls('clipboard_record_process')).toHaveLength(callsBeforeExcluded);
  });

  it('keeps text open actions clickable when shortcut is disabled and drops stale menu probes', async () => {
    bridge.snapshot.clipboardControls.shortcuts.openTarget.enabled = false;
    records = [
      { id: 'slow-link', kind: 'text', text: 'https://example.test/slow', date: '2026-11-15T12:00:00Z', isFavorite: false, isPinned: false },
      { id: 'plain-row', kind: 'text', text: 'Plain row', date: '2026-11-15T11:59:00Z', isFavorite: false, isPinned: false },
    ];
    let resolveProbe!: (value: 'link') => void;
    let deferFirstProbe = true;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_open_target') {
        const payload = args as { execute: boolean };
        if (!payload.execute && deferFirstProbe) {
          deferFirstProbe = false;
          return new Promise<'link'>((resolve) => { resolveProbe = resolve; });
        }
        return 'link';
      }
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('slow-link')).toBeTruthy());

    // Start a slow probe on slow-link, then right-click plain-row before it settles.
    fireEvent.contextMenu(row('slow-link'));
    fireEvent.contextMenu(row('plain-row'));
    expect(screen.getByRole('menu')).toBeTruthy();
    expect(row('plain-row').classList.contains('context-target')).toBe(true);
    await act(async () => { resolveProbe('link'); });
    expect(row('plain-row').classList.contains('context-target')).toBe(true);
    expect(screen.queryByRole('menuitem', { name: 'Open Link' })).toBeNull();
    fireEvent.pointerDown(document.body);

    // When shortcut is disabled, Open Link still appears clickable with '—' keycap.
    fireEvent.contextMenu(row('slow-link'));
    const openLink = await screen.findByRole('menuitem', { name: 'Open Link' });
    expect(openLink.querySelector('kbd')).toBeNull();
    const executeCallsBefore = calls('clipboard_open_target').filter(([, arg]) => (arg as { execute: boolean }).execute).length;
    fireEvent.keyDown(openLink, { key: 'o', code: 'KeyO', metaKey: true });
    expect(calls('clipboard_open_target').filter(([, arg]) => (arg as { execute: boolean }).execute)).toHaveLength(executeCallsBefore);
    fireEvent.click(openLink);
    await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toMatchObject({ recordId: 'slow-link', execute: true }));
  });

  it('groups file actions under Open with unified icon and shows missing-file toast on open failure', async () => {
    bridge.snapshot.window.clipboardDetailVisible = false;
    records = [
      records[0],
      records[1],
      { id: 'multi-files', kind: 'files', text: 'first.txt\nsecond.txt', date: '2026-11-14T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    let missingNextExecute = false;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_open_target') {
        const { execute } = args as { execute: boolean };
        if (execute && missingNextExecute) throw 'clipboard_file_missing';
        return 'file';
      }
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('pinned')).toBeTruthy());

    // Single and multi-file records both show Open (⌘O) with the unified icon synchronously and zero probes.
    fireEvent.contextMenu(row('pinned'));
    const menu = screen.getByRole('menu');
    const layout = [...menu.querySelectorAll('[role=menuitem], [role=separator]')].map((item) =>
      item.getAttribute('role') === 'separator' ? '/' : [item.querySelector('.record-menu-label')?.textContent, item.querySelector('kbd')?.textContent]);
    expect(layout).toEqual([
      ['Paste', '↵'], ['Paste as Path', '⌘↵'], ['Copy', '⌘C'], '/', ['Open', '⌘O'], '/',
      ['Remove tag', '⌘D'], ['Unpin', '⌘P'], ['Note', '⌘N'], '/', ['Delete', '⌘⌫'],
    ]);
    expect(within(menu).getByRole('menuitem', { name: 'Open' }).querySelector('svg.lucide-square-arrow-up-right-exit')).toBeTruthy();
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Paste as Path' }));
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'pastePaths' }));
    expect(calls('clipboard_open_target')).toHaveLength(0);

    fireEvent.contextMenu(row('multi-files'));
    expect(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Paste as Paths' })).toBeTruthy();
    const multiOpen = within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Open' });
    expect(multiOpen.querySelector('svg.lucide-square-arrow-up-right-exit')).toBeTruthy();
    expect(calls('clipboard_open_target')).toHaveLength(0);
    fireEvent.pointerDown(document.body);

    const togglesBefore = calls('records_details_toggle').length;
    const selectsBefore = calls('clipboard_details_select').length;
    fireEvent.contextMenu(row('pinned'));
    fireEvent.keyDown(document.activeElement!, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'pinned', execute: true, fileIndex: undefined }));
    expect(calls('records_details_toggle')).toHaveLength(togglesBefore);
    expect(calls('clipboard_details_select')).toHaveLength(selectsBefore);

    // Direct Cmd+O on a focused file row dispatches without toggling details, and shows top error toast when missing.
    const pinnedButton = row('pinned').querySelector<HTMLButtonElement>('.history-row-select')!;
    pinnedButton.focus();
    fireEvent.keyDown(pinnedButton, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => expect(calls('clipboard_open_target')).toHaveLength(2));
    expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'pinned', execute: true, fileIndex: undefined });
    expect(calls('records_details_toggle')).toHaveLength(togglesBefore);
    expect(calls('clipboard_details_select')).toHaveLength(selectsBefore);

    missingNextExecute = true;
    fireEvent.keyDown(pinnedButton, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => {
      const toast = document.querySelector('.clipboard-feedback-toast[data-feedback-kind="copyFileMissing"]');
      expect(toast?.getAttribute('data-tone')).toBe('error');
      expect(toast?.textContent).toBe('File not found');
    });
  });

  it('refreshes missing file rows immediately on clipboard_file_missing and strikes through missing noted file headers', async () => {
    records = [
      { id: 'live-file', kind: 'files', text: 'report.pdf', date: '2026-11-15T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'noted-file', kind: 'files', title: 'Quarterly report', text: 'gone.pdf', date: '2026-11-14T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    let liveExists = true;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_files') {
        const { recordId } = args as { recordId: string };
        if (recordId === 'live-file') {
          return {
            entries: [{ path: '/tmp/report.pdf', name: 'report.pdf', exists: liveExists, isDir: false, isImage: false, iconDataUrl: null }],
            totalCount: 1,
            hasFiles: true,
            hasFolders: false,
          };
        }
        if (recordId === 'noted-file') {
          return {
            entries: [{ path: '/tmp/gone.pdf', name: 'gone.pdf', exists: false, isDir: false, isImage: false, iconDataUrl: null }],
            totalCount: 1,
            hasFiles: true,
            hasFolders: false,
          };
        }
      }
      if (name === 'clipboard_open_target') {
        throw 'clipboard_file_missing';
      }
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('live-file').querySelector('.clipboard-file')?.getAttribute('data-missing')).toBe('false'));
    expect(row('noted-file').querySelector('.clipboard-note-header')?.getAttribute('data-missing')).toBe('true');
    expect(row('noted-file').querySelector('.clipboard-row-icon[data-file-icon="file"]')).toBeTruthy();
    expect(row('noted-file').querySelector('.clipboard-row-icon-missing')).toBeNull();

    liveExists = false;
    const liveButton = row('live-file').querySelector<HTMLButtonElement>('.history-row-select')!;
    liveButton.focus();
    fireEvent.keyDown(liveButton, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => {
      expect(row('live-file').querySelector('.clipboard-file')?.getAttribute('data-missing')).toBe('true');
      expect(row('live-file').querySelector('.clipboard-row-icon[data-file-icon="file"]')).toBeTruthy();
      expect(row('live-file').querySelector('.clipboard-row-icon-missing')).toBeNull();
    });
  });

  it('shows feedback toasts for pinned paste, paste errors, open actions, and missing-file drag', async () => {
    bridge.snapshot.window.clipboardPinned = true;
    records = [
      { id: 'doc-file', kind: 'files', text: 'doc.pdf', date: '2026-11-15T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'plain-text', kind: 'text', text: 'Plain sentence', date: '2026-11-14T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    let useResult: { status: string; copyStatus: string; code: string | null } = { status: 'dispatched', copyStatus: 'current', code: null };
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_record_use') return useResult;
      if (name === 'clipboard_open_target') {
        const { recordId } = args as { recordId: string };
        return recordId === 'doc-file' ? 'file' : null;
      }
      if (name === 'clipboard_record_drag') throw 'clipboard_file_missing';
      return original(name, args);
    });
    const toast = () => document.querySelector<HTMLElement>('.clipboard-feedback-toast');
    await mount('clipboard');
    await waitFor(() => expect(row('doc-file')).toBeTruthy());

    // Pinned paste success -> "Pasted" toast.
    const docBtn = row('doc-file').querySelector<HTMLButtonElement>('.history-row-select')!;
    docBtn.focus();
    fireEvent.keyDown(docBtn, { key: 'Enter', code: 'Enter' });
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('pasted');
      expect(toast()?.textContent).toBe('Pasted');
    });

    // Open success on a file -> "Opened" toast.
    fireEvent.keyDown(docBtn, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('opened');
      expect(toast()?.textContent).toBe('Opened');
    });

    // Paste OCR with no text -> "No text found" error toast.
    useResult = { status: 'failed', copyStatus: 'not_written', code: 'ocr_no_text' };
    fireEvent.keyDown(docBtn, { key: 'Enter', code: 'Enter' });
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('pasteNoText');
      expect(toast()?.getAttribute('data-tone')).toBe('error');
      expect(toast()?.textContent).toBe('No text found');
    });

    // Missing-file drag -> "File not found" error toast.
    fireEvent.dragStart(docBtn);
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('copyFileMissing');
      expect(toast()?.getAttribute('data-tone')).toBe('error');
      expect(toast()?.textContent).toBe('File not found');
    });
  });

  it('keeps a disabled shortcut inactive without removing the file open action', async () => {
    bridge.snapshot.clipboardControls.shortcuts.openTarget.enabled = false;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => name === 'clipboard_open_target' ? 'file' : original(name, args));
    await mount('clipboard');
    await waitFor(() => expect(row('pinned')).toBeTruthy());
    fireEvent.contextMenu(row('pinned'));
    const openItem = screen.getByRole('menuitem', { name: 'Open' });
    expect(openItem.querySelector('kbd')).toBeNull();
    fireEvent.keyDown(openItem, { key: 'o', code: 'KeyO', metaKey: true });
    expect(calls('clipboard_open_target')).toHaveLength(0);
    fireEvent.click(openItem);
    expect(calls('clipboard_open_target').at(-1)?.[1]).toMatchObject({ recordId: 'pinned', execute: true });
  });

  it('exposes Paste as Path and Open for local image files while keeping pixel screenshots unchanged', async () => {
    records = [
      { ...records[0], id: 'local-img', kind: 'image', text: '', hasFilePaths: true, isPinned: false, isFavorite: false },
      { ...records[0], id: 'raw-img', kind: 'image', text: '', isPinned: false, isFavorite: false },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => name === 'clipboard_open_target' ? 'file' : original(name, args));
    await mount('clipboard');
    await waitFor(() => expect(row('local-img')).toBeTruthy());

    // Local image context menu includes Paste as Path (with ⌘↵) and Open, and omits Paste as Image Text.
    fireEvent.contextMenu(row('local-img'));
    const localMenu = screen.getByRole('menu');
    expect(within(localMenu).queryByRole('menuitem', { name: 'Paste as Image Text' })).toBeNull();
    const pastePathItem = within(localMenu).getByRole('menuitem', { name: 'Paste as Path' });
    expect(pastePathItem.querySelector('kbd')?.textContent).toBe('⌘↵');
    expect(within(localMenu).getByRole('menuitem', { name: 'Open' })).toBeTruthy();
    fireEvent.click(pastePathItem);
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'local-img', action: 'pastePaths' }));

    // Cmd+Enter and Cmd+O on local image dispatch pastePaths and clipboard_open_target.
    const localButton = row('local-img').querySelector<HTMLButtonElement>('.history-row-select')!;
    localButton.focus();
    fireEvent.keyDown(localButton, { key: 'Enter', code: 'Enter', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'local-img', action: 'pastePaths' }));
    fireEvent.keyDown(localButton, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toMatchObject({ recordId: 'local-img', execute: true }));

    // Pure screenshot context menu omits Paste as Path and Open/Show in Finder, and Cmd+O is a no-op.
    const countBefore = calls('clipboard_open_target').length;
    fireEvent.contextMenu(row('raw-img'));
    const rawMenu = screen.getByRole('menu');
    expect(within(rawMenu).queryByRole('menuitem', { name: 'Paste as Path' })).toBeNull();
    expect(within(rawMenu).queryByRole('menuitem', { name: 'Open' })).toBeNull();
    expect(within(rawMenu).queryByRole('menuitem', { name: 'Show in Finder' })).toBeNull();
    fireEvent.pointerDown(document.body);
    const rawButton = row('raw-img').querySelector<HTMLButtonElement>('.history-row-select')!;
    rawButton.focus();
    fireEvent.keyDown(rawButton, { key: 'o', code: 'KeyO', metaKey: true });
    expect(calls('clipboard_open_target')).toHaveLength(countBefore);
  });

  it('exposes VoiceOver live announcements, pinned landmark, row metadata and focus restoration for menu and inline actions', async () => {
    const user = userEvent.setup();
    records = [
      { ...records[1], id: 'pinned-file', kind: 'files', text: 'report.pdf', title: 'Quarterly report', isPinned: true, isFavorite: true },
      { ...records[0], id: 'first-text', kind: 'text', text: 'First entry', isPinned: false, isFavorite: false },
      { ...records[0], id: 'second-text', kind: 'text', text: 'Second entry', isPinned: false, isFavorite: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));

    // No floating record-feedback caption element is mounted in the clipboard list.
    expect(document.querySelector('.clipboard-panel .record-feedback-live')).toBeNull();
    expect(document.querySelector('.clipboard-panel .record-feedback')).toBeNull();

    // Pinned section has a region landmark and rows expose kind, note, pin and favorite state.
    expect(screen.getByRole('region', { name: 'Pinned records' })).toBeTruthy();
    const pinnedButton = within(row('pinned-file')).getByRole('button', { name: 'Clipboard: report.pdf' });
    expect(pinnedButton.getAttribute('aria-description')).toBe('Files, Note: Quarterly report, Pinned, Tagged');

    // Switching category filter announces active filter and count politely without stealing focus.
    expect(screen.getByRole('button', { name: 'Filter records: All' })).toBeTruthy();
    const liveFilter = document.querySelector<HTMLElement>('.clipboard-panel .history-footer .sr-only[aria-live="polite"]')!;
    expect(liveFilter.textContent).toBe('');
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(liveFilter.textContent).toBe('Tag 1, 1 record'));
    selectFooterFilter('all');
    await waitFor(() => expect(liveFilter.textContent).toBe('All records, 3 records'));

    // Context-menu action returns focus to the record row instead of dropping to body.
    fireEvent.contextMenu(row('first-text'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Tag' }));
    await waitFor(() => expect(document.activeElement).toBe(within(row('first-text')).getByRole('button', { name: 'Clipboard: First entry' })));

    // Context-menu delete activation on a pinned record focuses Delete for immediate Enter and restores focus cleanly to the neighboring record.
    clickRowMenu('pinned-file', 'Delete');
    const deleteConfirmDialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    expect(document.activeElement).toBe(within(deleteConfirmDialog).getByRole('button', { name: 'Delete' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(document.activeElement).toBe(within(row('first-text')).getByRole('button', { name: 'Clipboard: First entry' }));
  });

  it('initiates native drag-out on dragstart, surfaces missing-file errors, and respects platform capability', async () => {
    const view = await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const selectButton = within(row('first')).getByRole('button', { name: /Clipboard: Saved text/ });
    expect(selectButton.getAttribute('draggable')).toBe('true');

    const dragEvent = new Event('dragstart', { bubbles: true, cancelable: true });
    selectButton.dispatchEvent(dragEvent);
    expect(dragEvent.defaultPrevented).toBe(true);
    await waitFor(() => expect(calls('clipboard_record_drag').at(-1)?.[1]).toEqual({ recordId: 'first' }));

    const previous = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) =>
      name === 'clipboard_record_drag' ? Promise.reject('clipboard_file_missing') : previous(name, args),
    );
    await act(async () => { fireEvent.dragStart(selectButton); });
    expect(document.querySelector('.clipboard-panel .record-feedback')).toBeNull();

    bridge.invoke.mockImplementation(async (name: string, args?: unknown) =>
      name === 'clipboard_record_drag' ? Promise.reject('cancelled') : previous(name, args),
    );
    await act(async () => { fireEvent.dragStart(selectButton); });
    expect(document.querySelector('.clipboard-panel .record-feedback')).toBeNull();
    view.unmount();

    bridge.snapshot.capabilities.clipboardDrag = false;
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const disabledButton = within(row('first')).getByRole('button', { name: /Clipboard: Saved text/ });
    expect(disabledButton.getAttribute('draggable')).toBe('false');
    const before = calls('clipboard_record_drag').length;
    fireEvent.dragStart(disabledButton);
    expect(calls('clipboard_record_drag')).toHaveLength(before);
  });

  it('renders unified 22px left type icons and compact single-line text for colors, links, emails, json, terminal, sql, code, token, time, and plain text', async () => {
    records = [
      { id: 'color-alpha', kind: 'text', text: 'rgba(255, 128, 0, 0.5)', date: '2026-11-24T00:10:00Z', isFavorite: false, isPinned: false },
      { id: 'link-row', kind: 'text', text: 'https://github.com/atheboron/nami', date: '2026-11-24T00:09:00Z', isFavorite: false, isPinned: false },
      { id: 'email-row', kind: 'text', text: 'hello@example.test', date: '2026-11-24T00:08:00Z', isFavorite: false, isPinned: false },
      { id: 'json-row', kind: 'text', text: '{"name":"nami","v":1}', date: '2026-11-24T00:07:00Z', isFavorite: false, isPinned: false },
      { id: 'terminal-row', kind: 'text', text: 'git commit -m "Add icons"', date: '2026-11-24T00:06:00Z', isFavorite: false, isPinned: false },
      { id: 'sql-row', kind: 'text', text: 'SELECT id, text FROM clipboard_records;', date: '2026-11-24T00:05:00Z', isFavorite: false, isPinned: false },
      { id: 'code-row', kind: 'text', text: 'const total = items.reduce((sum, x) => sum + x, 0);', date: '2026-11-24T00:04:00Z', isFavorite: false, isPinned: false },
      { id: 'token-row', kind: 'text', text: 'Bearer synth_token_value_0123456789abcdef', date: '2026-11-24T00:03:00Z', isFavorite: false, isPinned: false },
      { id: 'time-row', kind: 'text', text: '2026-12-03T20:30:00Z', date: '2026-11-24T00:02:00Z', isFavorite: false, isPinned: false },
      { id: 'plain-row', kind: 'text', text: 'First line\nSecond line', date: '2026-11-24T00:01:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(10));

    const colorEntry = row('color-alpha').querySelector<HTMLElement>('.clipboard-row-entry')!;
    const colorPreview = row('color-alpha').querySelector<HTMLElement>('.history-text-preview')!;
    expect(colorPreview.dataset.contentKind).toBe('color');
    expect(colorPreview.textContent).toBe('rgba(255, 128, 0, 0.5)');
    const colorIcon = colorEntry.querySelector<HTMLElement>('.clipboard-row-icon')!;
    expect(colorIcon.dataset.iconKind).toBe('color');
    expect(colorIcon.getAttribute('aria-hidden')).toBe('true');
    const swatch = colorIcon.querySelector<HTMLElement>('.clipboard-row-color-swatch')!;
    expect(swatch.dataset.alpha).toBe('true');
    expect(swatch.style.getPropertyValue('--swatch-color')).toBe('rgb(255 128 0 / 0.5)');

    const linkEntry = row('link-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    const linkPreview = row('link-row').querySelector<HTMLElement>('.history-text-preview')!;
    expect(linkPreview.dataset.contentKind).toBe('link');
    expect(linkPreview.textContent).toBe('https://github.com/atheboron/nami');
    const linkIcon = linkEntry.querySelector<HTMLElement>('.clipboard-row-icon')!;
    expect(linkIcon.dataset.iconKind).toBe('link');
    expect(linkIcon.querySelector('.clipboard-link-svg')).toBeTruthy();
    await waitFor(() => expect(calls('clipboard_link_favicons_prefetch')).toHaveLength(1));
    expect(calls('clipboard_link_favicons_prefetch')[0][1]).toEqual({ hosts: ['github.com'] });
    expect(linkPreview.querySelector('.clipboard-link-muted')?.textContent).toBe('https://');
    expect(linkPreview.querySelector('.clipboard-link-host')?.textContent).toBe('github.com');
    expect(linkPreview.querySelector('.clipboard-link-rest')?.textContent).toBe('/atheboron/nami');

    const emailEntry = row('email-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    const emailPreview = row('email-row').querySelector<HTMLElement>('.history-text-preview')!;
    expect(emailPreview.dataset.contentKind).toBe('email');
    expect(emailPreview.textContent).toBe('hello@example.test');
    expect(emailEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('email');
    expect(emailEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.emailProvider).toBeUndefined();
    const emailImg = emailEntry.querySelector<HTMLImageElement>('.clipboard-row-icon-email .clipboard-email-img');
    expect(emailImg).toBeTruthy();
    expect(emailImg?.getAttribute('src')).toBeTruthy();
    expect(emailPreview.querySelector('.clipboard-link-host')?.textContent).toBe('hello');

    const jsonEntry = row('json-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    expect(row('json-row').querySelector<HTMLElement>('.history-text-preview')?.dataset.contentKind).toBe('json');
    expect(jsonEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('json');
    expect(jsonEntry.querySelector('.clipboard-row-icon .lucide-braces')).toBeTruthy();

    const terminalEntry = row('terminal-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    expect(row('terminal-row').querySelector<HTMLElement>('.history-text-preview')?.dataset.contentKind).toBe('terminal');
    expect(terminalEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('terminal');
    expect(terminalEntry.querySelector('.clipboard-row-icon .lucide-terminal')).toBeTruthy();

    const sqlEntry = row('sql-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    expect(row('sql-row').querySelector<HTMLElement>('.history-text-preview')?.dataset.contentKind).toBe('sql');
    expect(sqlEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('code');
    expect(sqlEntry.querySelector('.clipboard-row-icon .lucide-code-2')).toBeTruthy();

    const codeEntry = row('code-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    expect(row('code-row').querySelector<HTMLElement>('.history-text-preview')?.dataset.contentKind).toBe('code');
    expect(codeEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('code');
    expect(codeEntry.querySelector('.clipboard-row-icon .lucide-code-2')).toBeTruthy();

    const tokenEntry = row('token-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    expect(row('token-row').querySelector<HTMLElement>('.history-text-preview')?.dataset.contentKind).toBe('token');
    expect(tokenEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('token');
    expect(tokenEntry.querySelector('.clipboard-row-icon .lucide-key-round')).toBeTruthy();

    const timeEntry = row('time-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    expect(row('time-row').querySelector<HTMLElement>('.history-text-preview')?.dataset.contentKind).toBe('time');
    expect(timeEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('time');
    expect(timeEntry.querySelector('.clipboard-row-icon .lucide-clock')).toBeTruthy();

    const plainEntry = row('plain-row').querySelector<HTMLElement>('.clipboard-row-entry')!;
    const plainPreview = row('plain-row').querySelector<HTMLElement>('.history-text-preview')!;
    expect(plainPreview.dataset.contentKind).toBeUndefined();
    expect(plainEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('text');
    expect(plainEntry.querySelector('.clipboard-row-icon .lucide-type')).toBeTruthy();
    expect(plainPreview.textContent).toBe('First line Second line');
  });

  it('folds multiline JSON and docs into dense single lines, middle-truncates complete titles, and end-truncates 256-char summaries without extra spans', async () => {
    const longTitle = 'Nami Rich Text Preview Max Threshold Test (256 KB)';
    const formattedJson = [
      '{',
      '    "model": "gpt-4o",',
      '    "temperature": 0.7,',
      '    "stream": true',
      '}',
    ].join('\n');
    const mixedDoc = [
      longTitle,
      '用于测试 Nami 详情页渲染富文本 HTML 在最大预览阈值下的性能、内存与排版表现。',
      '一级列表项 1.1：关键指标 — 清洗耗时、DOM 节点数、首帧绘制延迟',
      '1-A\trich_text::sanitize_html\t原始上限 1 MB\tActive',
      'export function benchmarkSection1(input: string) {',
      '  return input.length;',
      '}',
      '补充更多正文以确保总字符数稳定超过二百五十六个 Unicode 标量从而命中后端截断摘要路径。',
    ].join('\n');
    records = [
      { id: 'single-long', kind: 'text', text: longTitle, date: '2026-11-24T00:07:00Z', isFavorite: false, isPinned: false },
      { id: 'multiline-json', kind: 'text', text: formattedJson, date: '2026-11-24T00:06:00Z', isFavorite: false, isPinned: false },
      { id: 'mixed-doc', kind: 'text', text: mixedDoc, date: '2026-11-24T00:05:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));

    // Complete single-line long title retains pure-CSS middle truncation.
    const singlePreview = row('single-long').querySelector<HTMLElement>('.history-text-preview')!;
    const start = singlePreview.querySelector<HTMLElement>('.clipboard-row-truncate-start');
    const end = singlePreview.querySelector<HTMLElement>('.clipboard-row-truncate-end');
    expect(start?.textContent).toBeTruthy();
    expect(end?.textContent).toBeTruthy();
    expect(`${start!.textContent}${end!.textContent}`).toBe(longTitle);

    // Multiline formatted JSON folds indentation and line breaks so the row is never just `{`.
    const jsonEntry = row('multiline-json').querySelector<HTMLElement>('.clipboard-row-entry')!;
    const jsonPreview = row('multiline-json').querySelector<HTMLElement>('.history-text-preview')!;
    expect(jsonPreview.dataset.contentKind).toBe('json');
    expect(jsonEntry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('json');
    expect(jsonPreview.textContent).toBe('{ "model": "gpt-4o", "temperature": 0.7, "stream": true }');

    // Truncated >= 256-scalar multiline doc keeps plain text icon, folds subsequent lines,
    // and uses native single-node end ellipsis (no 3-span middle-truncate wrapper).
    const entry = row('mixed-doc').querySelector<HTMLElement>('.clipboard-row-entry')!;
    const preview = row('mixed-doc').querySelector<HTMLElement>('.history-text-preview')!;
    expect(preview.dataset.contentKind).toBeUndefined();
    expect(entry.querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('text');
    expect(preview.textContent).toContain(longTitle);
    expect(preview.textContent).toContain('用于测试 Nami 详情页渲染富文本 HTML');
    expect(preview.querySelector('.clipboard-row-middle-truncate')).toBeNull();
  });

  it('batches remote favicon prefetch for public hosts, updates on event, skips private hosts, and respects settings', async () => {
    records = [
      { id: 'remote-a', kind: 'text', text: 'https://docs.rs/tauri/latest/tauri/', date: '2026-11-24T00:05:00Z', isFavorite: false, isPinned: false },
      { id: 'remote-b', kind: 'text', text: 'https://docs.rs/serde/latest/serde/', date: '2026-11-24T00:04:00Z', isFavorite: false, isPinned: false },
      { id: 'brand-gh', kind: 'text', text: 'https://github.com/atheboron/nami', date: '2026-11-24T00:03:00Z', isFavorite: false, isPinned: false },
      { id: 'local-url', kind: 'text', text: 'http://localhost:3000/admin', date: '2026-11-24T00:02:00Z', isFavorite: false, isPinned: false },
      { id: 'lan-url', kind: 'text', text: 'http://192.168.1.1/login', date: '2026-11-24T00:01:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(5));

    // All deduplicated public HTTP/HTTPS hosts are prefetched, and loading keeps the default link icon (zero blank placeholder).
    await waitFor(() => expect(calls('clipboard_link_favicons_prefetch')).toHaveLength(1));
    expect((calls('clipboard_link_favicons_prefetch')[0][1] as { hosts: string[] }).hosts.slice().sort()).toEqual(['docs.rs', 'github.com']);
    expect(row('remote-a').querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('link');
    expect(row('remote-a').querySelector('.clipboard-row-icon-link .clipboard-link-svg')).toBeTruthy();
    expect(row('brand-gh').querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('link');
    expect(row('brand-gh').querySelector('.clipboard-row-icon-link .clipboard-link-svg')).toBeTruthy();
    expect(row('local-url').querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('link');
    expect(row('local-url').querySelector('.clipboard-row-icon.clipboard-row-icon-link .clipboard-link-svg[data-icon="web-url"]')).toBeTruthy();
    expect(row('local-url').querySelector('.clipboard-link-svg.lucide-link-2')).toBeNull();
    expect(row('local-url').querySelector('.clipboard-row-icon-tinted')).toBeNull();
    expect(row('local-url').querySelectorAll('.clipboard-link-svg linearGradient')).toHaveLength(0);
    expect(row('lan-url').querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('link');
    expect(row('lan-url').querySelector('.clipboard-row-icon.clipboard-row-icon-link .clipboard-link-svg')).toBeTruthy();

    await emit('clipboard_favicon_updated', { host: 'docs.rs', ready: true });
    await emit('clipboard_favicon_updated', { host: 'github.com', ready: true });
    await waitFor(() => expect(row('remote-a').querySelector<HTMLImageElement>('.clipboard-favicon-img')?.getAttribute('src')).toBe('nami-media://localhost/favicon/docs.rs'));
    expect(row('remote-b').querySelector<HTMLImageElement>('.clipboard-favicon-img')?.getAttribute('src')).toBe('nami-media://localhost/favicon/docs.rs');
    await waitFor(() => expect(row('brand-gh').querySelector<HTMLImageElement>('.clipboard-favicon-img')?.getAttribute('src')).toBe('nami-media://localhost/favicon/github.com'));

    // Image error falls back cleanly to the bare chain link SVG icon.
    fireEvent.error(row('remote-a').querySelector<HTMLImageElement>('.clipboard-favicon-img')!);
    await waitFor(() => expect(row('remote-a').querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('link'));
    expect(row('remote-a').querySelector('.clipboard-row-icon-link .clipboard-link-svg')).toBeTruthy();

    // Disabling link previews reverts all remote favicons (including mainstream sites) to the generic chain link icon.
    await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, linkPreviewEnabled: false });
    await waitFor(() => expect(row('remote-b').querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('link'));
    expect(row('brand-gh').querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('link');
    expect(row('brand-gh').querySelector('.clipboard-row-icon-link .clipboard-link-svg')).toBeTruthy();
  });

  it('shows default link icons for all URLs when link preview is disabled, keeps email icons, and fetches favicons once enabled', async () => {
    bridge.snapshot.clipboardControls.linkPreviewEnabled = false;
    records = [
      { id: 'url-gh', kind: 'text', text: 'https://github.com/atheboron/nami', date: '2026-11-24T00:05:00Z', isFavorite: false, isPinned: false },
      { id: 'url-bili', kind: 'text', text: 'https://b23.tv/BV1xx411c7mD', date: '2026-11-24T00:04:00Z', isFavorite: false, isPinned: false },
      { id: 'url-gmail', kind: 'text', text: 'https://mail.google.com/mail/u/0/#inbox', date: '2026-11-24T00:03:00Z', isFavorite: false, isPinned: false },
      { id: 'url-oauth-hash', kind: 'text', text: 'https://tenant.example.com/cb#access_token=secret123', date: '2026-11-24T00:02:30Z', isFavorite: false, isPinned: false },
      { id: 'url-oauth-both', kind: 'text', text: 'https://auth.example.com/cb?v=1#id_token=jwt123', date: '2026-11-24T00:02:15Z', isFavorite: false, isPinned: false },
      { id: 'email-addr', kind: 'text', text: 'alice@gmail.com', date: '2026-11-24T00:02:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(6));

    expect(calls('clipboard_link_favicons_prefetch')).toHaveLength(0);
    for (const id of ['url-gh', 'url-bili', 'url-gmail']) {
      expect(row(id).querySelector<HTMLElement>('.clipboard-row-icon')?.dataset.iconKind).toBe('link');
      expect(row(id).querySelector('.clipboard-row-icon-link .clipboard-link-svg')).toBeTruthy();
    }
    expect(row('email-addr').querySelector('.clipboard-row-icon-email[data-email-provider="gmail"] img.clipboard-email-img')).toBeTruthy();

    await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, linkPreviewEnabled: true });
    await waitFor(() => expect(calls('clipboard_link_favicons_prefetch')).toHaveLength(1));
    const prefetched = ((calls('clipboard_link_favicons_prefetch')[0][1] as { hosts: string[] }).hosts).slice().sort();
    expect(prefetched).toEqual(['b23.tv', 'github.com', 'mail.google.com']);
  });

  it('keeps ready favicon status across 3s window hibernate and busts image URL when stale refresh updates icon', async () => {
    records = [
      { id: 'url-docs', kind: 'text', text: 'https://docs.rs/tauri/latest/tauri/', date: '2026-11-24T00:05:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    await waitFor(() => expect(calls('clipboard_link_favicons_prefetch')).toHaveLength(1));

    await emit('clipboard_favicon_updated', { host: 'docs.rs', ready: true });
    await waitFor(() => expect(row('url-docs').querySelector<HTMLImageElement>('.clipboard-favicon-img')).toBeTruthy());
    const baseSrc = row('url-docs').querySelector<HTMLImageElement>('.clipboard-favicon-img')!.getAttribute('src')!;
    expect(baseSrc.startsWith('nami-media://localhost/favicon/docs.rs')).toBe(true);

    // Stale background refresh with updated icon bumps host revision without clearing ready status.
    await emit('clipboard_favicon_updated', { host: 'docs.rs', ready: true, updated: true });
    await waitFor(() => {
      const nextSrc = row('url-docs').querySelector<HTMLImageElement>('.clipboard-favicon-img')?.getAttribute('src') ?? '';
      expect(nextSrc).not.toBe(baseSrc);
      expect(nextSrc).toMatch(/\?v=\d+-1$/);
    });
    const updatedSrc = row('url-docs').querySelector<HTMLImageElement>('.clipboard-favicon-img')!.getAttribute('src')!;

    // Hiding the clipboard for >3s hibernates offscreen caches while preserving ready favicons on reopen.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      bridge.snapshot = {
        ...bridge.snapshot,
        window: { ...bridge.snapshot.window, clipboardVisible: false },
      };
      await emit('window_state', bridge.snapshot.window);
      await act(async () => { vi.advanceTimersByTime(3_100); });

      bridge.snapshot = {
        ...bridge.snapshot,
        window: { ...bridge.snapshot.window, clipboardVisible: true },
      };
      await emit('window_state', bridge.snapshot.window);
      await act(async () => { vi.advanceTimersByTime(60); });
    } finally {
      vi.useRealTimers();
    }

    await waitFor(() => expect(row('url-docs').querySelector<HTMLImageElement>('.clipboard-favicon-img')?.getAttribute('src')).toBe(updatedSrc));
    expect(calls('clipboard_link_favicons_prefetch')).toHaveLength(1);
  });

  it('shares a single IntersectionObserver instance across multiple link rows', async () => {
    const OriginalIO = globalThis.IntersectionObserver;
    let createdCount = 0;
    const observed = new Set<Element>();
    class SpyIntersectionObserver implements IntersectionObserver {
      readonly root = null;
      readonly rootMargin = '';
      readonly scrollMargin = '';
      readonly thresholds = [0];
      private readonly cb: IntersectionObserverCallback;
      constructor(cb: IntersectionObserverCallback) {
        createdCount += 1;
        this.cb = cb;
      }
      observe(target: Element) {
        observed.add(target);
        this.cb([{ isIntersecting: true, target } as IntersectionObserverEntry], this);
      }
      unobserve(target: Element) {
        observed.delete(target);
      }
      disconnect() {
        observed.clear();
      }
      takeRecords() {
        return [];
      }
    }
    globalThis.IntersectionObserver = SpyIntersectionObserver;
    try {
      records = [
        { id: 'host-1', kind: 'text', text: 'https://alpha.example.org/a', date: '2026-11-24T00:05:00Z', isFavorite: false, isPinned: false },
        { id: 'host-2', kind: 'text', text: 'https://beta.example.org/b', date: '2026-11-24T00:04:00Z', isFavorite: false, isPinned: false },
        { id: 'host-3', kind: 'text', text: 'https://gamma.example.org/c', date: '2026-11-24T00:03:00Z', isFavorite: false, isPinned: false },
        { id: 'host-4', kind: 'text', text: 'https://delta.example.org/d', date: '2026-11-24T00:02:00Z', isFavorite: false, isPinned: false },
      ];
      await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(4));
      await waitFor(() => expect(calls('clipboard_link_favicons_prefetch')).toHaveLength(1));
      expect(createdCount).toBe(1);
    } finally {
      globalThis.IntersectionObserver = OriginalIO;
    }
  });

  it('keeps Space and custom preview shortcuts working after selecting, pinning, favoriting, filter, and body/scrollbar focus loss', async () => {
    bridge.snapshot.window.clipboardDetailVisible = false;
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const { shortcuts } = bridge.snapshot.clipboardControls;
    await emit('clipboard_controls_changed', {
      shortcuts: { ...shortcuts, preview: { enabled: true, binding: { code: 'Space', modifiers: [] } } },
    });

    const pressSpace = (target: Document | Element | Window, repeat = false) =>
      fireEvent.keyDown(target, { key: ' ', code: 'Space', repeat });

    // Leaving a focused record for document.body still toggles its details.
    row('first').querySelector<HTMLButtonElement>('.history-row-select')!.focus();
    (document.activeElement as HTMLElement | null)?.blur();
    expect(document.activeElement).toBe(document.body);
    expect(pressSpace(document.body)).toBe(false);
    expect(calls('records_details_toggle').at(-1)?.[1]).toEqual({ recordId: 'first' });

    // Pinning via context menu moves the record to the pinned section; Space still opens details for that record after blur.
    clickRowMenu('first', 'Pin');
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'pin' }));
    (document.activeElement as HTMLElement | null)?.blur();
    expect(pressSpace(document.documentElement)).toBe(false);
    expect(calls('records_details_toggle').at(-1)?.[1]).toEqual({ recordId: 'first' });

    // Focusing another row and pressing Space opens details for that row without triggering unintended updates.
    const pinnedRowButton = row('pinned').querySelector<HTMLButtonElement>('.history-row-select')!;
    const updatesBefore = calls('clipboard_record_update').length;
    act(() => pinnedRowButton.focus());
    expect(pressSpace(pinnedRowButton)).toBe(false);
    expect(calls('clipboard_record_update')).toHaveLength(updatesBefore);
    expect(calls('records_details_toggle').at(-1)?.[1]).toEqual({ recordId: 'pinned' });

    // Repeat Space prevents scrolling without firing a second toggle.
    const togglesBeforeRepeat = calls('records_details_toggle').length;
    expect(pressSpace(document.body, true)).toBe(false);
    expect(calls('records_details_toggle')).toHaveLength(togglesBeforeRepeat);

    // Empty search box toggles preview on Space; non-empty search box allows Space for text editing.
    const search = screen.getByRole<HTMLInputElement>('searchbox');
    act(() => search.focus());
    expect(pressSpace(search)).toBe(false);
    expect(calls('records_details_toggle')).toHaveLength(togglesBeforeRepeat + 1);
    fireEvent.change(search, { target: { value: 'hello' } });
    expect(pressSpace(search)).toBe(true);
    expect(calls('records_details_toggle')).toHaveLength(togglesBeforeRepeat + 1);

    // Even when details is open and a filter yields zero records, Space still collapses details.
    await windowState({ clipboardDetailVisible: true, rightExtent: bridge.snapshot.window.clipboardDetailWidth });
    selectFooterFilter('image');
    await waitFor(() => expect(listRows()).toHaveLength(0));
    (document.activeElement as HTMLElement | null)?.blur();
    expect(pressSpace(document.body)).toBe(false);
    expect(calls('records_details_toggle').at(-1)?.[1]).toBeUndefined();
  });

  it('ignores unbound Option+Return while plain Return still pastes the focused record', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const select = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    select.focus();
    await userEvent.setup().keyboard('{Alt>}{Enter}{/Alt}');
    expect(calls('clipboard_record_use')).toHaveLength(0);
    await userEvent.setup().keyboard('{Enter}');
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });
  });

  it('exposes single Copy without Copy as Plain Text in a rich-text record menu', async () => {
    records[0] = { ...records[0], hasRichText: true };
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    fireEvent.contextMenu(row('first'));
    const menu = within(screen.getByRole('menu'));
    expect(menu.getByRole('menuitem', { name: 'Copy' })).toBeTruthy();
    expect(menu.queryByRole('menuitem', { name: 'Copy as Plain Text' })).toBeNull();
    expect(menu.getByRole('menuitem', { name: 'Paste as Plain Text' })).toBeTruthy();
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('renders plain and rich text items cleanly without row headings under the Text filter', async () => {
    records = [
      { ...records[0], id: 'plain-1', kind: 'text', text: 'Plain item', isPinned: false, isFavorite: false },
      { ...records[0], id: 'rich-1', kind: 'text', text: 'Rich item', hasRichText: true, isPinned: false, isFavorite: false },
      { ...records[0], id: 'img-1', kind: 'image', text: '', isPinned: false, isFavorite: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));
    for (const id of ['plain-1', 'rich-1', 'img-1']) {
      expect(row(id).querySelector('.history-row-heading')).toBeNull();
    }

    selectFooterFilter('text');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(row('plain-1').textContent).toContain('Plain item');
    expect(row('rich-1').textContent).toContain('Rich item');
  });

  it('auto-opens details after hovering a record for the configured delay and respects cancellation guards', async () => {
    bridge.snapshot.clipboardControls.hoverPreviewEnabled = false;
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    vi.useFakeTimers();
    try {
      // When disabled: hovering never opens details.
      fireEvent.mouseMove(row('first'), { clientX: 40, clientY: 80 });
      await act(async () => { vi.advanceTimersByTime(1500); });
      expect(calls('records_details_toggle')).toHaveLength(0);

      // Enable auto-open preview with 600ms delay via live settings broadcast.
      bridge.snapshot.clipboardControls.hoverPreviewEnabled = true;
      bridge.snapshot.clipboardControls.hoverPreviewDelayMs = 600;
      await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));

      // Leaving the row cancels pending preview instead of opening details.
      fireEvent.mouseMove(row('first'), { clientX: 42, clientY: 82 });
      await act(async () => { vi.advanceTimersByTime(400); });
      fireEvent.pointerLeave(row('first'), { relatedTarget: document.body });
      await act(async () => { vi.advanceTimersByTime(700); });
      expect(calls('records_details_toggle')).toHaveLength(0);

      // Switching rows resets the timer; staying on the second row past the delay opens details.
      fireEvent.mouseMove(row('first'), { clientX: 44, clientY: 82 });
      await act(async () => { vi.advanceTimersByTime(400); });
      fireEvent.pointerLeave(row('first'), { relatedTarget: row('pinned') });
      fireEvent.mouseMove(row('pinned'), { clientX: 44, clientY: 20 });
      await act(async () => { vi.advanceTimersByTime(500); });
      expect(calls('records_details_toggle')).toHaveLength(0);
      await act(async () => { vi.advanceTimersByTime(100); });
      expect(calls('records_details_toggle')).toHaveLength(1);
      expect(calls('records_details_toggle')[0]?.[1]).toEqual({ recordId: 'pinned', fromHover: true });

      // Manually closing details suppresses reopening in place until moving to another row.
      await windowState({ clipboardDetailVisible: true, clipboardDetailId: 'pinned' });
      await windowState({ clipboardDetailVisible: false });
      fireEvent.mouseMove(row('pinned'), { clientX: 46, clientY: 20 });
      await act(async () => { vi.advanceTimersByTime(800); });
      expect(calls('records_details_toggle')).toHaveLength(1);

      // Moving to another row lifts suppression and opens details after the delay.
      fireEvent.pointerLeave(row('pinned'), { relatedTarget: row('first') });
      fireEvent.mouseMove(row('first'), { clientX: 46, clientY: 84 });
      await act(async () => { vi.advanceTimersByTime(600); });
      expect(calls('records_details_toggle')).toHaveLength(2);
      expect(calls('records_details_toggle')[1]?.[1]).toEqual({ recordId: 'first', fromHover: true });

      // Close details again, then verify leaving rows, scrolling, or pressing ArrowUp cancels pending timers.
      await windowState({ clipboardDetailVisible: false });
      fireEvent.pointerLeave(row('first'), { relatedTarget: document.body });
      fireEvent.mouseMove(row('first'), { clientX: 48, clientY: 84 });
      await act(async () => { vi.advanceTimersByTime(300); });
      fireEvent.scroll(document.querySelector('.history-list')!);
      await act(async () => { vi.advanceTimersByTime(500); });
      expect(calls('records_details_toggle')).toHaveLength(2);

      // mouseLeave alone (without pointerLeave) cancels pending preview.
      fireEvent.mouseMove(row('first'), { clientX: 49, clientY: 84 });
      await act(async () => { vi.advanceTimersByTime(300); });
      fireEvent.mouseLeave(row('first'), { relatedTarget: document.body });
      await act(async () => { vi.advanceTimersByTime(500); });
      expect(calls('records_details_toggle')).toHaveLength(2);

      // document mouseleave (without window blur) cancels pending preview.
      fireEvent.mouseMove(row('first'), { clientX: 49, clientY: 86 });
      await act(async () => { vi.advanceTimersByTime(300); });
      fireEvent(document, new MouseEvent('mouseleave'));
      await act(async () => { vi.advanceTimersByTime(500); });
      expect(calls('records_details_toggle')).toHaveLength(2);

      fireEvent.mouseMove(row('first'), { clientX: 50, clientY: 84 });
      await act(async () => { vi.advanceTimersByTime(300); });
      row('first').querySelector<HTMLButtonElement>('.history-row-select')!.focus();
      fireEvent.keyDown(row('first').querySelector('.history-row-select')!, { key: 'ArrowUp', code: 'ArrowUp' });
      await act(async () => { vi.advanceTimersByTime(800); });
      expect(calls('records_details_toggle')).toHaveLength(2);

      // 0ms delay opens immediately upon real pointer movement.
      bridge.snapshot.clipboardControls.hoverPreviewDelayMs = 0;
      await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      fireEvent.mouseMove(row('pinned'), { clientX: 52, clientY: 22 });
      expect(calls('records_details_toggle')).toHaveLength(3);
      expect(calls('records_details_toggle')[2]?.[1]).toEqual({ recordId: 'pinned', fromHover: true });
    } finally {
      vi.useRealTimers();
    }
  });

  it('provides hover tooltip bubbles without native title conflicts for every clipboard control button', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());

    const searchInput = screen.getByRole('searchbox', { name: 'Search clipboard' });
    fireEvent.change(searchInput, { target: { value: 'Saved' } });
    const clearSearchButton = await screen.findByRole('button', { name: 'Clear search' });
    expect(clearSearchButton.querySelector('svg')).toBeTruthy();
    expect(clearSearchButton.querySelector('.history-symbol')).toBeNull();

    // List rows expose actions via context menu rather than inline row buttons.
    expect(row('first').querySelector('.history-row-actions')).toBeNull();
    fireEvent.contextMenu(row('first'));
    expect(screen.getByRole('menuitem', { name: 'Note' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // Clipboard panel icon controls omit hover tooltip bubbles and native titles while keeping localized aria-labels.
    const panel = screen.getByRole('region', { name: 'Clipboard' });
    const iconControlButtons = Array.from(panel.querySelectorAll<HTMLButtonElement>('button:not(.history-row-select):not([hidden]):not(:disabled)'));
    expect(iconControlButtons.length).toBeGreaterThanOrEqual(5);
    for (const button of iconControlButtons) {
      expect(button.hasAttribute('data-tooltip')).toBe(false);
      expect(button.getAttribute('title')).toBeNull();
      fireEvent.mouseOver(button);
      expect(screen.queryByRole('tooltip')).toBeNull();
    }

    // Toolbar buttons remain localized via aria-label between en and zh-CN without rendering bubbles.
    const pinButton = screen.getByRole('button', { name: 'Pin window' });
    fireEvent.mouseOver(pinButton);
    expect(screen.queryByRole('tooltip')).toBeNull();
    await emit('locale_changed', 'zh-CN');
    await waitFor(() => expect(screen.getByRole('button', { name: '固定窗口' }).hasAttribute('data-tooltip')).toBe(false));
    await emit('locale_changed', 'en');
    await waitFor(() => expect(screen.getByRole('button', { name: 'Pin window' }).hasAttribute('data-tooltip')).toBe(false));

    const helpButton = screen.getByRole('button', { name: 'Shortcuts' });
    fireEvent.mouseOut(pinButton, { relatedTarget: helpButton });
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Text-labeled dialog action buttons do not show redundant tooltip bubbles.
    fireEvent.change(searchInput, { target: { value: '' } });
    await waitFor(() => expect(row('pinned')).toBeTruthy());
    clickRowMenu('pinned', 'Delete');
    const confirmDialog = await screen.findByRole('alertdialog');
    const confirmCancel = within(confirmDialog).getByRole('button', { name: 'Cancel' });
    const confirmDelete = within(confirmDialog).getByRole('button', { name: 'Delete' });
    expect(confirmCancel.hasAttribute('data-tooltip')).toBe(false);
    expect(confirmDelete.hasAttribute('data-tooltip')).toBe(false);
    fireEvent.mouseOver(confirmDelete);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('restores row focus after closing ⌘K HotKey popover and clears ⌘ badges when recordsEditorOpen turns true', async () => {
    records = [
      { id: 'img-1', date: '2026-11-29T00:00:00Z', kind: 'image', text: '', title: '', hasFilePaths: false, isFavorite: false, isPinned: false },
      { id: 'txt-1', date: '2026-11-29T00:00:01Z', kind: 'text', text: 'Second row', title: '', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('img-1')).toBeTruthy());

    // 1) ⌘K focuses shortcuts dialog, supports ArrowDown/ArrowUp scrolling, and Esc restores focus to the list row.
    const rowButton = row('img-1').querySelector<HTMLButtonElement>('.history-row-select')!;
    act(() => rowButton.focus());
    fireEvent.keyDown(rowButton, { key: 'k', code: 'KeyK', metaKey: true });
    const shortcutsDialog = await screen.findByRole('dialog', { name: 'Shortcuts' });
    expect(document.activeElement).toBe(shortcutsDialog);
    const scroller = shortcutsDialog.querySelector<HTMLElement>('.history-shortcuts-scroll')!;
    Object.defineProperties(scroller, {
      clientHeight: { configurable: true, value: 120 },
      scrollHeight: { configurable: true, value: 420 },
    });
    const scrollToSpy = vi.spyOn(scroller, 'scrollTo');
    fireEvent.keyDown(shortcutsDialog, { key: 'ArrowDown', code: 'ArrowDown' });
    expect(scrollToSpy).toHaveBeenCalledWith({ top: 40 });
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull());
    expect(document.activeElement).toBe(rowButton);

    // 2) Holding ⌘ shows quick-paste badges, and recordsEditorOpen immediately suppresses them.
    fireEvent.keyDown(window, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(row('img-1').querySelector('.clipboard-quick-paste-hint')?.textContent).toBe('1');
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: true });
    expect(row('img-1').querySelector('.clipboard-quick-paste-hint')).toBeNull();
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: false });
    expect(row('img-1').querySelector('.clipboard-quick-paste-hint')).toBeNull();
  });

  it('clears pendingDelete on session reopen, blocks Escape during cross-webview recordsEditorOpen, highlights active detail row, and restores focus after cancel', async () => {
    records = [
      { id: 'pin-1', date: '2026-11-29T00:00:00Z', kind: 'text', text: 'Pinned item', title: '', isFavorite: false, isPinned: true },
      { id: 'ord-1', date: '2026-11-29T00:00:01Z', kind: 'text', text: 'Ordinary item', title: '', isFavorite: false, isPinned: false },
    ];
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'search';
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'ord-1';
    await mount('clipboard');
    await waitFor(() => expect(row('ord-1')).toBeTruthy());

    // 1) Left list highlights the record currently displayed in Detail even when search has focus (selected === null).
    expect(row('ord-1').hasAttribute('data-record-target')).toBe(true);

    // 2) Pressing Escape while a cross-webview editor is open (recordsEditorOpen) routes to records_editor_escape and never hides the clipboard window.
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: true });
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(calls('records_editor_escape')).toHaveLength(1));
    expect(calls('window_hide')).toHaveLength(0);
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: false });

    // 3) Cancelling marked delete restores focus to the row once recordsEditorOpen clears.
    act(() => { row('pin-1').querySelector<HTMLButtonElement>('.history-row-select')!.focus(); });
    clickRowMenu('pin-1', 'Delete');
    const confirmDialog = await screen.findByRole('alertdialog');
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: true });
    fireEvent.click(within(confirmDialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: false });
    await waitFor(() => expect(document.activeElement).toBe(row('pin-1').querySelector('.history-row-select')));

    // 4) Reopening the workspace (new recordsSession) dismisses any open pendingDelete dialog cleanly.
    clickRowMenu('pin-1', 'Delete');
    expect(await screen.findByRole('alertdialog')).toBeTruthy();
    await emit('window_state', { ...bridge.snapshot.window, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());

    // 5) Opening HotKey via ⌘K dismisses an open filter popover cleanly and never shows icon tooltips.
    const pinBtn = screen.getByRole('button', { name: 'Pin window' });
    fireEvent.click(filterTrigger());
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'k', code: 'KeyK', metaKey: true });
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    expect(screen.queryByRole('tooltip')).toBeNull();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull());

    // 6) Pressing ⌘⌫ from the search box on a marked record returns focus to the search box on cancel.
    const searchInput = screen.getByRole('searchbox');
    act(() => searchInput.focus());
    fireEvent.keyDown(searchInput, { key: 'Backspace', code: 'Backspace', metaKey: true });
    const searchDeleteDialog = await screen.findByRole('alertdialog');
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: true });
    fireEvent.click(within(searchDeleteDialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: false });
    await waitFor(() => expect(document.activeElement).toBe(searchInput));

    // 7) Context menu: hovering background button does not pop tooltip over menu; re-right-clicking same row repositions anchor; Escape closes only menu even if focus fell to body.
    fireEvent.contextMenu(row('ord-1'), { clientX: 40, clientY: 60 });
    expect(await screen.findByRole('menu')).toBeTruthy();
    expect((document.querySelector('.record-menu-anchor') as HTMLElement).style.left).toBe('40px');
    fireEvent.contextMenu(row('ord-1'), { clientX: 180, clientY: 140 });
    await waitFor(() => expect((document.querySelector('.record-menu-anchor') as HTMLElement).style.left).toBe('180px'));
    expect((document.querySelector('.record-menu-anchor') as HTMLElement).style.top).toBe('140px');
    // Moving the pointer over a menu item transfers focus like native NSMenu (single highlight).
    const favMenuItem = screen.getByRole('menuitem', { name: 'Tag' });
    fireEvent.pointerMove(favMenuItem, { clientX: 195, clientY: 200 });
    expect(document.activeElement).toBe(favMenuItem);
    fireEvent.mouseOver(pinBtn);
    expect(screen.queryByRole('tooltip')).toBeNull();
    (document.activeElement as HTMLElement | null)?.blur();
    const hidesBefore = calls('window_hide').length;
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(calls('window_hide')).toHaveLength(hidesBefore);

    // 8) Context menu target removed by background refresh clears stale menu so keyboard navigation still works.
    fireEvent.contextMenu(row('ord-1'));
    expect(await screen.findByRole('menu')).toBeTruthy();
    records = [records[0]];
    await emit('clipboard_changed', 99);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    act(() => { searchInput.focus(); });
    fireEvent.keyDown(searchInput, { key: 'ArrowDown', code: 'ArrowDown' });
    expect(document.activeElement).toBe(row('pin-1').querySelector('.history-row-select'));

    // 9) ClipboardEditor Escape still closes the modal when focus slipped to document.body, and cross-webview records_escape_requested closes both Note and DeleteConfirm.
    fireEvent.keyDown(row('pin-1').querySelector('.history-row-select')!, { key: 'n', code: 'KeyN', metaKey: true });
    expect(await screen.findByRole('dialog', { name: 'Note' })).toBeTruthy();
    (document.activeElement as HTMLElement | null)?.blur();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull());

    fireEvent.keyDown(row('pin-1').querySelector('.history-row-select')!, { key: 'n', code: 'KeyN', metaKey: true });
    expect(await screen.findByRole('dialog', { name: 'Note' })).toBeTruthy();
    await emit('records_escape_requested', undefined);
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull());

    clickRowMenu('pin-1', 'Delete');
    expect(await screen.findByRole('alertdialog')).toBeTruthy();
    await emit('records_escape_requested', undefined);
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
  });

  it('highlights the default initial target in search mode, updates on typed search, and skips unpinned activate preview', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'search';
    bridge.snapshot.window.clipboardPinned = false;
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    // Opening in search mode immediately highlights the default keyboard target row (first unpinned record).
    expect(row('first').getAttribute('data-record-target')).toBe('true');

    // Typing a query keeps the keyboard target row highlighted so Enter target is visually clear.
    const searchInput = screen.getByRole('searchbox', { name: 'Search clipboard' });
    fireEvent.change(searchInput, { target: { value: 'Saved' } });
    await waitFor(() => expect(row('first').getAttribute('data-record-target')).toBe('true'));

    // Clicking an unpinned row activates directly without emitting a transient clipboard_details_select preview.
    const selectsBefore = calls('clipboard_details_select').length;
    fireEvent.click(row('first').querySelector('.history-row-select')!);
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });
    expect(calls('clipboard_details_select')).toHaveLength(selectsBefore);
  });

  it('caches file list previews across virtual-list remounts within the same session', async () => {
    const fileRecord = { ...records[0], id: 'files-1', kind: 'files' as const, text: '["/tmp/a.txt"]' };
    records = [fileRecord];
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_files') {
        return [{ path: '/tmp/a.txt', name: 'a.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }];
      }
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(within(row('files-1')).getByText('a.txt')).toBeTruthy());
    expect(calls('clipboard_files')).toHaveLength(1);

    // Filter away and return within the same session so FilesPreview unmounts and remounts.
    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(0));
    selectFooterFilter('all');
    await waitFor(() => expect(within(row('files-1')).getByText('a.txt')).toBeTruthy());
    expect(calls('clipboard_files')).toHaveLength(1);
  });

  it('localizes ClipboardEditor labels in zh-CN, collapses detail toggle to one IPC, and allows deleting unrelated rows during processing', async () => {
    bridge.snapshot.locale = 'zh-CN';
    records = [
      { id: 'first', kind: 'text', text: 'First row', date: '2026-11-16T10:00:00Z', isFavorite: false, isPinned: false },
      { id: 'second', kind: 'text', text: 'Second row', date: '2026-11-16T09:00:00Z', isFavorite: false, isPinned: false },
    ];
    let finishProcess: () => void = () => {};
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_process') return new Promise<void>((resolve) => { finishProcess = resolve; });
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    // 1) Localized ClipboardEditor labels and newline hint in zh-CN.
    clickRowMenu('first', '备注');
    const dialog = await screen.findByRole('dialog', { name: '备注' });
    expect(await within(dialog).findByRole('textbox', { name: '标题' })).toBeTruthy();
    const contentBox = within(dialog).getByRole('textbox', { name: '内容' });
    expect(contentBox.getAttribute('aria-description')).toBe('Shift+Enter 换行，Enter 保存');
    expect(within(dialog).getByRole('button', { name: '保存' })).toBeTruthy();
    expect(within(dialog).getByRole('button', { name: '取消' })).toBeTruthy();
    fireEvent.click(within(dialog).getByRole('button', { name: '取消' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: '备注' })).toBeNull());

    // 2) Expanding details via toolbar sends one atomic records_details_toggle IPC without redundant clipboard_details_select.
    const selectsBefore = calls('clipboard_details_select').length;
    fireEvent.click(screen.getByRole('button', { name: '展开预览' }));
    await waitFor(() => expect(calls('records_details_toggle')).toHaveLength(1));
    expect(calls('records_details_toggle')[0][1]).toEqual({ recordId: 'first' });
    expect(calls('clipboard_details_select')).toHaveLength(selectsBefore);
    expect(screen.getByRole('button', { name: '筛选记录: 全部' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '固定窗口' })).toBeTruthy();

    // 3) While first is translating, first cannot be deleted, but unrelated second can still be deleted.
    clickRowMenu('first', '翻译');
    fireEvent.contextMenu(row('first'));
    expect((screen.getByRole('menuitem', { name: '删除' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    fireEvent.contextMenu(row('second'));
    const secondDelete = screen.getByRole('menuitem', { name: '删除' }) as HTMLButtonElement;
    expect(secondDelete.disabled).toBe(false);
    await act(async () => fireEvent.click(secondDelete));
    await waitFor(() => expect(listRows()).toHaveLength(1));
    await act(async () => finishProcess());
  });

  it('does not block keyboard navigation or tooltips while HotKey popover is closing and exposes FloatingPanel anchor side and origin', async () => {
    records = [
      { id: 'first', kind: 'text', text: 'First row', date: '2026-11-16T10:00:00Z', isFavorite: false, isPinned: false },
      { id: 'second', kind: 'text', text: 'Second row', date: '2026-11-16T09:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    // Open and close HotKey popover; during its 120ms fade-out, list navigation and tooltips work immediately.
    const firstRowBtn = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    act(() => firstRowBtn.focus());
    fireEvent.keyDown(firstRowBtn, { key: 'k', code: 'KeyK', metaKey: true });
    expect(document.querySelector('.history-shortcuts-panel:not([data-closing=true])')).toBeTruthy();

    fireEvent.keyDown(window, { key: 'Escape' });
    expect(document.querySelector<HTMLElement>('.history-shortcuts-panel')?.dataset.closing).toBe('true');
    expect(document.activeElement).toBe(firstRowBtn);

    fireEvent.keyDown(firstRowBtn, { key: 'ArrowDown', code: 'ArrowDown' });
    expect(document.activeElement).toBe(row('second').querySelector('.history-row-select'));

    const pinButton = screen.getByRole('button', { name: 'Pin window' });
    fireEvent.mouseOver(pinButton);
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Context menu exposes data-side and --panel-origin-x based on available vertical space and right-edge clamping.
    const rectSpy = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains('record-menu-anchor')) {
        const left = Number.parseFloat(this.style.left || '0');
        const top = Number.parseFloat(this.style.top || '0');
        return { x: left, y: top, left, top, right: left, bottom: top, width: 0, height: 0, toJSON: () => ({}) } as DOMRect;
      }
      if (this.classList.contains('record-context-menu')) {
        return { x: 0, y: 0, left: 0, top: 0, right: 216, bottom: 260, width: 216, height: 260, toJSON: () => ({}) } as DOMRect;
      }
      return { x: 0, y: 0, left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) } as DOMRect;
    });
    const originalHeight = window.innerHeight;
    const originalWidth = window.innerWidth;
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: 500 });
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 320 });
    try {
      fireEvent.contextMenu(row('first'), { clientX: 40, clientY: 80 });
      const bottomMenu = screen.getByRole('menu', { name: 'Actions' });
      expect(bottomMenu.getAttribute('data-side')).toBe('bottom');
      expect(bottomMenu.style.getPropertyValue('--panel-origin-x')).toBe('0px');

      fireEvent.keyDown(bottomMenu, { key: 'Escape' });
      fireEvent.contextMenu(row('second'), { clientX: 280, clientY: 440 });
      const topMenu = screen.getByRole('menu', { name: 'Actions' });
      expect(topMenu.getAttribute('data-side')).toBe('top');
      expect(topMenu.style.getPropertyValue('--panel-origin-x')).toBe('184px');
    } finally {
      rectSpy.mockRestore();
      Object.defineProperty(window, 'innerHeight', { configurable: true, value: originalHeight });
      Object.defineProperty(window, 'innerWidth', { configurable: true, value: originalWidth });
    }
  });

  it('dismisses HotKey popover when clicking footer controls or list rows without clicking through, while keeping clicks inside the card open', async () => {
    const user = userEvent.setup();
    records = [
      { id: 'first', kind: 'text', text: 'First row', date: '2026-11-16T10:00:00Z', isFavorite: false, isPinned: false },
      { id: 'second', kind: 'text', text: 'Second row', date: '2026-11-16T09:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const helpButton = screen.getByRole('button', { name: 'Shortcuts' });

    // Clicking inside the popover keeps it open.
    await user.click(helpButton);
    const dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
    await user.click(within(dialog).getByText('Paste'));
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();

    // Clicking the footer filter trigger outside the card closes the card without opening the filter menu.
    const trigger = filterTrigger();
    await user.click(trigger);
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
    expect(trigger.getAttribute('aria-expanded')).toBe('false');

    // Clicking the footer record count closes the card.
    await user.click(helpButton);
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    await user.click(document.querySelector('.history-record-count')!);
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();

    // Clicking a record row while the card is open closes the card without pasting; the next click pastes normally.
    await user.click(helpButton);
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    const rowButton = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    await user.click(rowButton);
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
    expect(calls('clipboard_record_use')).toHaveLength(0);

    await user.click(rowButton);
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(1));
  });

  it('suppresses hover state, tooltips, and row action reveal while dragging or moving the clipboard window and recovers on real pointer motion', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      records = [
        { id: 'first', kind: 'text', text: 'First row', title: 'Noted row', date: '2026-11-16T10:00:00Z', isFavorite: false, isPinned: false },
        { id: 'second', kind: 'text', text: 'Second row', date: '2026-11-16T09:00:00Z', isFavorite: false, isPinned: false },
      ];
      await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(2));

      const panel = document.querySelector<HTMLElement>('.clipboard-panel')!;
      const dragStrip = panel.querySelector<HTMLElement>('.drag-strip')!;
      const wordmark = panel.querySelector<HTMLElement>('.history-wordmark')!;
      const pinButton = screen.getByRole('button', { name: 'Pin window' });
      const helpButton = screen.getByRole('button', { name: 'Shortcuts' });
      const firstRow = row('first');

      // Clipboard icons never show hover tooltip bubbles.
      fireEvent.mouseOver(pinButton);
      expect(screen.queryByRole('tooltip')).toBeNull();

      // 1) Pressing a drag region activates windowMoving synchronously (closing the drag.js async IPC gap).
      fireEvent.pointerDown(dragStrip, { button: 0, detail: 1 });
      fireEvent.mouseDown(dragStrip, { button: 0, detail: 1 });
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      expect(screen.queryByRole('tooltip')).toBeNull();

      // Mouse-dragged hover events (buttons=1) sweeping across toolbar / row / footer buttons must not reveal notes or show tooltips.
      fireEvent.pointerOver(pinButton, { buttons: 1 });
      fireEvent.mouseOver(pinButton, { buttons: 1 });
      expect(screen.queryByRole('tooltip')).toBeNull();

      fireEvent.pointerEnter(firstRow, { buttons: 1 });
      fireEvent.mouseEnter(firstRow, { buttons: 1 });
      expect(firstRow.getAttribute('data-note-revealed')).toBe('false');
      expect(screen.queryByRole('tooltip')).toBeNull();

      // 2) Window moves via performWindowDragWithEvent: followed immediately by WebKit's synthetic pointerover/mouseover (buttons=0, no pointermove).
      fireEvent(window, new Event('nami:window-moving'));
      fireEvent(window, new Event('nami:window-moved'));
      fireEvent.pointerOver(helpButton, { buttons: 0 });
      fireEvent.mouseOver(helpButton, { buttons: 0 });
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      expect(screen.queryByRole('tooltip')).toBeNull();

      // Even after the settle window passes without pointermove, CSS data-window-moving stays set to mask WebKit's stuck :hover.
      await act(async () => { vi.advanceTimersByTime(150); });
      expect(document.documentElement.dataset.windowMoving).toBe('true');

      // 3) Real unpressed pointermove immediately unlocks CSS :hover while keeping clipboard icons free of tooltips.
      fireEvent.pointerMove(pinButton, { buttons: 0, clientX: 180, clientY: 20 });
      expect(document.documentElement.dataset.windowMoving).toBeUndefined();
      expect(screen.queryByRole('tooltip')).toBeNull();

      // 3b) Stationary synthetic mousemove during window motion stays suppressed; moving to new coords unlocks immediately.
      fireEvent(window, new Event('nami:window-resized'));
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      fireEvent.mouseMove(pinButton, { buttons: 0, clientX: 180, clientY: 20 });
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      expect(pinButton.dataset.hovered).toBeUndefined();
      await act(async () => { vi.advanceTimersByTime(20); });
      fireEvent.mouseMove(firstRow, { buttons: 0, clientX: 140, clientY: 120 });
      expect(document.documentElement.dataset.windowMoving).toBeUndefined();

      // 4) Clicking a drag region without moving the window clears windowMoving on release.
      fireEvent.pointerDown(wordmark, { button: 0, detail: 1 });
      fireEvent.mouseDown(wordmark, { button: 0, detail: 1 });
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      fireEvent.pointerUp(wordmark, { button: 0 });
      fireEvent.mouseUp(wordmark, { button: 0 });
      expect(document.documentElement.dataset.windowMoving).toBeUndefined();

      // 5) Clicking a button immediately after window motion still works at 0ms latency and exits windowMoving.
      fireEvent(window, new Event('nami:window-moved'));
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      fireEvent.pointerDown(pinButton, { button: 0 });
      fireEvent.mouseDown(pinButton, { button: 0 });
      expect(document.documentElement.dataset.windowMoving).toBeUndefined();
    } finally {
      vi.useRealTimers();
    }
  });

  it('tracks data-hover-inactive and data-focus-modality across blur, mouseleave, hover-reset, popovers, pointer clicks, and keyboard navigation', async () => {
    records = [{ id: 'first', kind: 'text', text: 'First record', date: '2026-11-30T10:00:00Z', isFavorite: false, isPinned: false }];
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());

    const rootDataset = document.documentElement.dataset;
    const pinButton = screen.getByRole('button', { name: 'Pin window' });
    const filterButton = document.querySelector<HTMLButtonElement>('.history-filter-trigger')!;

    expect(rootDataset.hoverInactive).toBeUndefined();
    expect(rootDataset.focusModality).toBeUndefined();

    // Record initial pointer position at (50, 50).
    fireEvent.pointerMove(pinButton, { buttons: 0, clientX: 50, clientY: 50 });
    expect(rootDataset.hoverInactive).toBeUndefined();

    // 1) mouseleave, blur, visibilitychange(hidden), nami:hover-reset, and suppressHover() engage data-hover-inactive.
    fireEvent.mouseLeave(document);
    expect(rootDataset.hoverInactive).toBe('true');

    // Clicking or pressing does NOT clear data-hover-inactive, while setting data-focus-modality="pointer".
    fireEvent.pointerDown(pinButton, { button: 0 });
    fireEvent.mouseDown(pinButton, { button: 0 });
    fireEvent.click(pinButton);
    expect(rootDataset.hoverInactive).toBe('true');
    expect(rootDataset.focusModality).toBe('pointer');

    // Same-coordinate synthetic pointermove does NOT clear data-hover-inactive.
    fireEvent.pointerMove(pinButton, { buttons: 0, clientX: 50, clientY: 50 });
    expect(rootDataset.hoverInactive).toBe('true');

    // Real coordinate-changing unpressed pointermove inside viewport clears data-hover-inactive.
    fireEvent.pointerMove(pinButton, { buttons: 0, clientX: 60, clientY: 50 });
    expect(rootDataset.hoverInactive).toBeUndefined();

    fireEvent(window, new Event('blur'));
    expect(rootDataset.hoverInactive).toBe('true');
    fireEvent.pointerMove(pinButton, { buttons: 0, clientX: 70, clientY: 50 });
    expect(rootDataset.hoverInactive).toBeUndefined();

    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' });
    fireEvent(document, new Event('visibilitychange'));
    expect(rootDataset.hoverInactive).toBe('true');
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' });
    fireEvent.pointerMove(pinButton, { buttons: 0, clientX: 80, clientY: 50 });
    expect(rootDataset.hoverInactive).toBeUndefined();

    fireEvent(window, new Event('nami:hover-reset'));
    expect(rootDataset.hoverInactive).toBe('true');
    fireEvent.pointerMove(pinButton, { buttons: 0, clientX: 90, clientY: 50 });
    expect(rootDataset.hoverInactive).toBeUndefined();

    suppressHover();
    expect(rootDataset.hoverInactive).toBe('true');
    fireEvent.pointerMove(pinButton, { buttons: 0, clientX: 100, clientY: 50 });
    expect(rootDataset.hoverInactive).toBeUndefined();

    // 2) Keyboard modality: modifier keys preserve pointer modality; Tab/Arrow/Escape clears it.
    fireEvent.pointerDown(filterButton, { button: 0 });
    expect(rootDataset.focusModality).toBe('pointer');
    fireEvent.keyDown(window, { key: 'Shift', code: 'ShiftLeft' });
    expect(rootDataset.focusModality).toBe('pointer');
    fireEvent.keyDown(window, { key: 'Meta', code: 'MetaLeft' });
    expect(rootDataset.focusModality).toBe('pointer');
    fireEvent.keyDown(window, { key: 'Tab', code: 'Tab' });
    expect(rootDataset.focusModality).toBeUndefined();

    // 3) Opening and closing FloatingPanel category filter suppresses hover without leaving stuck buttons.
    fireEvent.pointerDown(filterButton, { button: 0 });
    fireEvent.click(filterButton);
    expect(document.querySelector('.history-filter-popover')).toBeTruthy();
    expect(rootDataset.hoverInactive).toBe('true');
    expect(rootDataset.focusModality).toBe('pointer');

    fireEvent.pointerMove(document.body, { buttons: 0, clientX: 110, clientY: 60 });
    expect(rootDataset.hoverInactive).toBeUndefined();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(document.querySelector('.history-filter-popover')).toBeNull());
    expect(rootDataset.hoverInactive).toBe('true');

    // 4) CSS invariants: :hover gates both moving & inactive, :focus-visible keeps outline: none unconditional,
    // and bookmark row inline actions rely solely on data-row-active / :focus-within.
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');

    expect(stylesCss).not.toMatch(/:where\(:root:not\(\[data-window-moving=true\]\)\)/);
    expect(clipboardCss).not.toMatch(/:where\(:root:not\(\[data-window-moving=true\]\)\)/);
    expect(settingsCss).not.toMatch(/:where\(:root:not\(\[data-window-moving=true\]\)\)/);
    expect(clipboardCss).toContain(':where(:root:not([data-window-moving=true], [data-hover-inactive=true])) .clipboard-smart-files-more-button[data-hovered=true]:not(:disabled)');
    expect(settingsCss).toContain(':where(:root:not([data-window-moving=true], [data-hover-inactive=true])) .settings-help-trigger[data-hovered="true"]');
    expect(stylesCss).toContain('.history-panel .history-toolbar > .icon-button:focus-visible');
    expect(stylesCss).toMatch(/\.history-row-actions\s+\.icon-button\.history-delete:focus-visible\s*\{\s*outline:\s*none;\s*\}/);
    expect(stylesCss).toContain(':where(:root:not([data-focus-modality=pointer])) .history-panel .history-toolbar > .icon-button:focus-visible');
    expect(stylesCss).not.toMatch(/\.history-filter-bookmark-row:hover\s+\.history-filter-row-actions/);
    expect(clipboardCss).toContain(':is(.clipboard-smart-row, .clipboard-smart-header, .clipboard-curl-endpoint, .clipboard-smart-jwt-section) .clipboard-smart-icon-button { opacity: 0; transition: opacity 0ms,');
    expect(clipboardCss).toContain('opacity: 1; transition: opacity 70ms ease-out,');
    expect(clipboardCss).not.toContain('opacity 110ms ease-out 120ms');
    expect(clipboardCss).toContain(':where(:root:not([data-focus-modality=pointer])) :is(.clipboard-smart-row, .clipboard-smart-header, .clipboard-curl-endpoint, .clipboard-smart-jwt-section):focus-within .clipboard-smart-icon-button:not(:disabled)');
    expect(clipboardCss).not.toMatch(/\.clipboard-navigation-confirm\s*\{\s*position:\s*absolute;\s*inset:\s*0;/);
    expect(stylesCss).not.toContain('.clipboard-navigation-confirm');
  });

  it('tracks single-target button data-hovered across adjacent buttons, pointer/window/modal resets, and enforces CSS invariants', async () => {
    bridge.snapshot.capabilities.nativeHistory = false;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    records = [
      { id: 'first', kind: 'text', text: 'First record', date: '2026-11-30T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true },
    ];
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_detail') {
        const targetId = (args as { recordId: string }).recordId;
        const found = records.find(({ id }) => id === targetId)!;
        return { ...found, title: found.title ?? '', width: null, height: null, size: null, characterCount: found.text.length, files: [] };
      }
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());

    const detailPane = await screen.findByRole('region', { name: 'Clipboard preview' });
    await waitFor(() => expect(detailPane.querySelector('.clipboard-detail-text')?.textContent).toBe('First record'));

    const detailActions = detailPane.querySelector<HTMLElement>('.clipboard-detail-toolbar .history-row-actions')!;
    const pinActionBtn = within(detailActions).getByRole('button', { name: 'Unpin' });
    const deleteActionBtn = within(detailActions).getByRole('button', { name: 'Delete' });
    const disabledCheckBtn = within(detailActions).getByRole<HTMLButtonElement>('button', { name: 'Copy' });
    const inertBtn = document.createElement('button');
    inertBtn.type = 'button';
    const inertWrap = document.createElement('div');
    inertWrap.setAttribute('inert', '');
    inertWrap.appendChild(inertBtn);
    document.body.appendChild(inertWrap);

    try {
      // Moving onto Pin sets data-hovered="true" exclusively on Pin.
      fireEvent.pointerMove(pinActionBtn, { buttons: 0, clientX: 20, clientY: 20 });
      expect(pinActionBtn.dataset.hovered).toBe('true');
      expect(deleteActionBtn.dataset.hovered).toBeUndefined();
      expect(document.querySelectorAll('[data-hovered="true"]')).toHaveLength(1);

      // Moving directly to adjacent Delete synchronously clears Pin and marks only Delete.
      fireEvent.pointerMove(deleteActionBtn, { buttons: 0, clientX: 45, clientY: 20 });
      expect(pinActionBtn.dataset.hovered).toBeUndefined();
      expect(deleteActionBtn.dataset.hovered).toBe('true');
      expect(document.querySelectorAll('[data-hovered="true"]')).toHaveLength(1);

      // Moving onto non-button space clears data-hovered.
      fireEvent.pointerMove(detailPane, { buttons: 0, clientX: 100, clientY: 100 });
      expect(document.querySelectorAll('[data-hovered="true"]')).toHaveLength(0);

      // mouseleave, blur, pointercancel, visibilitychange(hidden), nami:hover-reset, nami:window-moving, and suppressHover() clear data-hovered.
      const triggers: Array<() => void> = [
        () => fireEvent.mouseLeave(document),
        () => fireEvent(window, new Event('blur')),
        () => fireEvent(document, new Event('pointercancel')),
        () => {
          Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' });
          fireEvent(document, new Event('visibilitychange'));
          Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' });
        },
        () => fireEvent(window, new Event('nami:hover-reset')),
        () => fireEvent(window, new Event('nami:window-moving')),
        () => suppressHover(),
      ];
      let moveX = 120;
      for (const trigger of triggers) {
        moveX += 5;
        fireEvent.pointerMove(pinActionBtn, { buttons: 0, clientX: moveX, clientY: 20 });
        expect(pinActionBtn.dataset.hovered).toBe('true');
        trigger();
        expect(pinActionBtn.dataset.hovered).toBeUndefined();
        expect(document.querySelectorAll('[data-hovered="true"]')).toHaveLength(0);
        // Unlock hoverInactive / windowMoving before next cycle.
        moveX += 5;
        fireEvent.pointerMove(document.body, { buttons: 0, clientX: moveX, clientY: 80 });
      }

      // Disabled, aria-disabled, and [inert] buttons never receive data-hovered="true".
      disabledCheckBtn.disabled = true;
      fireEvent.pointerMove(disabledCheckBtn, { buttons: 0, clientX: 10, clientY: 15 });
      expect(disabledCheckBtn.dataset.hovered).toBeUndefined();
      disabledCheckBtn.disabled = false;
      disabledCheckBtn.setAttribute('aria-disabled', 'true');
      fireEvent.pointerMove(disabledCheckBtn, { buttons: 0, clientX: 11, clientY: 15 });
      expect(disabledCheckBtn.dataset.hovered).toBeUndefined();
      disabledCheckBtn.removeAttribute('aria-disabled');
      fireEvent.pointerMove(inertBtn, { buttons: 0, clientX: 12, clientY: 15 });
      expect(inertBtn.dataset.hovered).toBeUndefined();

      // Non-modifier keyDown clears active button data-hovered immediately, whereas bare modifier keys preserve it.
      fireEvent.pointerMove(pinActionBtn, { buttons: 0, clientX: 25, clientY: 20 });
      expect(pinActionBtn.dataset.hovered).toBe('true');
      fireEvent.keyDown(document.body, { key: 'Meta', code: 'MetaLeft', metaKey: true });
      expect(pinActionBtn.dataset.hovered).toBe('true');
      fireEvent.keyDown(document.body, { key: 'ArrowDown', code: 'ArrowDown' });
      expect(pinActionBtn.dataset.hovered).toBeUndefined();
      expect(document.querySelectorAll('[data-hovered="true"]')).toHaveLength(0);

      // Opening and closing an inline modal in ClipboardDetail clears data-hovered.
      fireEvent.pointerMove(deleteActionBtn, { buttons: 0, clientX: 46, clientY: 20 });
      expect(deleteActionBtn.dataset.hovered).toBe('true');
      fireEvent.click(deleteActionBtn);
      const cancelBtn = await screen.findByRole('button', { name: 'Cancel' });
      expect(deleteActionBtn.dataset.hovered).toBeUndefined();
      expect(document.querySelectorAll('[data-hovered="true"]')).toHaveLength(0);
      fireEvent.pointerMove(cancelBtn, { buttons: 0, clientX: 60, clientY: 90 });
      expect(cancelBtn.dataset.hovered).toBe('true');
      fireEvent.click(cancelBtn);
      await waitFor(() => expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull());
      expect(document.querySelectorAll('[data-hovered="true"]')).toHaveLength(0);
    } finally {
      inertWrap.remove();
    }

    const stylesCss = readFileSync('src/styles.css', 'utf8');
    expect(stylesCss).toContain(':where(:root:not([data-window-moving=true], [data-hover-inactive=true])) .history-row-actions .icon-button[data-hovered=true]:not(:disabled)');
    expect(stylesCss).toContain(':where(:root:not([data-window-moving=true], [data-hover-inactive=true])) .history-row-actions .icon-button.history-delete[data-hovered=true]:not(:disabled)');
    expect(stylesCss).toMatch(/\.history-symbol\s*\{[^}]*pointer-events:\s*none;/);
    expect(stylesCss).not.toMatch(/\.history-row-actions\s+\.icon-button[^{]*\{[^}]*transition:[^;]*background-color/);
  });

  it('updates unified 1..9 quick-paste slots and enforces page tail bounds during scrolled in-place pin/unpin/delete patches', async () => {
    records = [
      { id: 'pinned-old', kind: 'text', text: 'Old pinned', date: '2026-01-01T00:00:00Z', isFavorite: false, isPinned: true },
      { id: 'recent-1', kind: 'text', text: 'Recent 1', date: '2026-11-30T10:00:00Z', isFavorite: false, isPinned: false },
      { id: 'recent-2', kind: 'text', text: 'Recent 2', date: '2026-11-30T09:00:00Z', isFavorite: false, isPinned: false },
    ];
    queryHandler = async () => ({
      records: structuredClone(records),
      cursor,
      hasMore: true,
      totalRecords: 50,
    });
    const defaultInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_record_update') {
        const { recordId, action } = args as { recordId: string; action: string };
        return Promise.resolve(action === 'pin' ? { isPinned: recordId === 'recent-1' } : {});
      }
      return defaultInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));

    const search = screen.getByRole('searchbox');
    const pressDigit = (digit: number) => fireEvent.keyDown(search, { key: String(digit), code: `Digit${digit}`, metaKey: true });

    // Scroll down so updates take the deferred in-place patch path.
    const scroller = document.querySelector<HTMLElement>('.history-list')!;
    Object.defineProperty(scroller, 'scrollTop', { value: 120, writable: true, configurable: true });
    fireEvent.scroll(scroller);

    // 1) Pin recent-1 while scrolled -> sorted ahead of pinned-old by date and receives slot 1 while Meta is held.
    clickRowMenu('recent-1', 'Pin');
    await waitFor(() => expect(row('recent-1').classList.contains('pinned')).toBe(true));
    fireEvent.keyDown(search, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(row('recent-1').querySelector('.clipboard-quick-paste-hint')?.textContent).toBe('1');
    expect(row('pinned-old').querySelector('.clipboard-quick-paste-hint')?.textContent).toBe('2');
    expect(row('recent-2').querySelector('.clipboard-quick-paste-hint')?.textContent).toBe('3');
    expect(row('recent-1').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBe('Meta+1');
    pressDigit(1);
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'recent-1', action: 'paste' });
    fireEvent.keyUp(search, { key: 'Meta', code: 'MetaLeft', metaKey: false });

    // 2) Unpin pinned-old (date 2026-01-01 < tail 2026-11-30 with hasMore=true) -> removed from current page; recent-2 becomes slot 2.
    clickRowMenu('pinned-old', 'Unpin');
    await waitFor(() => expect(document.querySelector('[data-record-id="pinned-old"]')).toBeNull());
    expect(row('recent-2').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBe('Meta+2');

    // 3) Delete pinned recent-1 -> recent-2 becomes slot 1; slot 2 is now empty.
    clickRowMenu('recent-1', 'Delete');
    await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(document.querySelector('[data-record-id="recent-1"]')).toBeNull());
    expect(row('recent-2').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBe('Meta+1');
    const usesBefore2 = calls('clipboard_record_use').length;
    pressDigit(2);
    expect(calls('clipboard_record_use')).toHaveLength(usesBefore2);
  });

  it('preserves restored scroll position when revisiting a scrolled virtualized category instead of snapping to top', async () => {
    records = Array.from({ length: 40 }, (_, index) => ({
      id: `item-${index}`,
      kind: index === 39 ? 'image' : 'text',
      text: `Clipboard item ${index}`,
      date: new Date(Date.UTC(2026, 10, 30, 12, 0, 40 - index)).toISOString(),
      isFavorite: false,
      isPinned: false,
    }));
    await mount('clipboard');
    await waitFor(() => expect(listRows().length).toBeGreaterThan(0));

    const scroller = document.querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(scroller, {
      clientHeight: { value: 240, configurable: true },
      scrollHeight: { value: 2400, configurable: true },
    });
    let currentScrollTop = 0;
    Object.defineProperty(scroller, 'scrollTop', {
      get: () => currentScrollTop,
      set: (value: number) => { currentScrollTop = value; },
      configurable: true,
    });
    scroller.scrollTo = ((options?: ScrollToOptions | number, y?: number) => {
      if (typeof options === 'number') currentScrollTop = y ?? 0;
      else if (options && typeof options.top === 'number') currentScrollTop = options.top;
    }) as HTMLElement['scrollTo'];

    // Scroll All down to 900px so virtualized row 0 is unmounted.
    currentScrollTop = 900;
    fireEvent.scroll(scroller);
    await waitFor(() => expect(document.querySelector('[data-record-id="item-0"]')).toBeNull());

    // Switch to Images and back to All -> scrollTop must stay restored at 900px, and focus must land on the restored visible row (not item-0 or document.body).
    selectFooterFilter('image');
    await waitFor(() => expect(row('item-39')).toBeTruthy());
    selectFooterFilter('all');
    await waitFor(() => expect(currentScrollTop).toBe(900));
    await waitFor(() => {
      const activeRow = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>('.history-row');
      expect(activeRow?.dataset.recordId).toBeTruthy();
      expect(activeRow?.dataset.recordId).not.toBe('item-0');
    });
    expect(currentScrollTop).toBe(900);
    expect(document.querySelector('[data-record-id="item-0"]')).toBeNull();
    const focusedId = (document.activeElement as HTMLElement).closest<HTMLElement>('.history-row')!.dataset.recordId!;
    fireEvent.keyDown(document.activeElement!, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: focusedId, action: 'activate' }));
  });

  it('renders 256-char note summary on hover without detail IPC, reflects updated summary after immediate refresh, keeps brief-inactive file image previews warm, and localizes zh-CN chrome a11y labels (C9, C10, C12)', async () => {
    bridge.snapshot.locale = 'zh-CN';
    const prefix = 'P'.repeat(260);
    let noteSummary = prefix.slice(0, 256);
    records = [
      { id: 'note-1', kind: 'text', title: 'Pinned Note', text: noteSummary, date: '2026-11-30T12:00:00Z', isFavorite: false, isPinned: true },
      { id: 'file-img', kind: 'files', text: '["/synthetic/pic.png"]', date: '2026-11-30T11:59:00Z', isFavorite: false, isPinned: false },
    ];
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_files') {
        return [{ path: '/synthetic/pic.png', name: 'pic.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }];
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(row('note-1')).toBeTruthy());

    // C12: zh-CN localized Pinned landmark and RecordMenu label.
    expect(screen.getByRole('region', { name: '置顶记录' })).toBeTruthy();
    fireEvent.contextMenu(row('note-1'), { clientX: 80, clientY: 80 });
    expect(await screen.findByRole('menu', { name: '操作' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // C9: Note hover renders existing 256-char summary directly without clipboard_record_detail IPC.
    fireEvent.mouseEnter(row('note-1'));
    expect(row('note-1').querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('true');
    expect(row('note-1').querySelector('.clipboard-note-text')?.textContent).toBe(noteSummary);
    expect(calls('clipboard_record_detail')).toHaveLength(0);
    fireEvent.mouseLeave(row('note-1'));
    await emit('clipboard_changed', { revision: 2 });
    await act(async () => {});
    fireEvent.mouseEnter(row('note-1'));
    expect(row('note-1').querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('true');
    expect(calls('clipboard_record_detail')).toHaveLength(0);
    fireEvent.mouseLeave(row('note-1'));

    // C9: Immediate clipboard_changed updates list summary reflected on next hover.
    noteSummary = 'UPDATED_SUMMARY';
    records[0] = { ...records[0], text: noteSummary };
    await emit('clipboard_changed', { revision: 3, immediate: true });
    await act(async () => {});
    fireEvent.mouseEnter(row('note-1'));
    expect(row('note-1').querySelector('.clipboard-note-text')?.textContent).toBe('UPDATED_SUMMARY');
    expect(calls('clipboard_record_detail')).toHaveLength(0);

    // C10: Brief inactivity (< 20s) keeps single-image file thumbnail mounted instead of flashing white.
    await waitFor(() => expect(row('file-img').querySelector('.clipboard-file-thumb img')).toBeTruthy());
    await windowState({ clipboardVisible: false, clipboardExtent: 0 });
    expect(row('file-img').querySelector('.clipboard-file-thumb img')).toBeTruthy();
  });

  it('supports keyboard navigation, Escape dismissal without hiding clipboard, outside-click swallow, and edit reclassification in the filter dropdown', async () => {
    const user = userEvent.setup();
    records = [
      { id: 'plain-row', kind: 'text', text: 'Regular note', date: '2026-12-01T10:03:00Z', isFavorite: false, isPinned: false },
      { id: 'link-row', kind: 'text', textSubtype: 'link', text: 'https://example.test/start', date: '2026-12-01T10:02:00Z', isFavorite: false, isPinned: false },
      { id: 'email-row', kind: 'text', textSubtype: 'email', text: 'team@example.test', date: '2026-12-01T10:01:00Z', isFavorite: false, isPinned: false },
      { id: 'color-row', kind: 'text', textSubtype: 'color', text: '#3b82f6', date: '2026-12-01T10:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(4));

    // Open filter dropdown -> Escape closes dropdown without hiding clipboard window.
    await user.click(filterTrigger());
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(calls('window_hide')).toHaveLength(0);

    // Open filter dropdown -> clicking a row underneath dismisses dropdown without pasting the row.
    await user.click(filterTrigger());
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    await user.click(row('plain-row').querySelector<HTMLButtonElement>('.history-row-select')!);
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(calls('clipboard_record_use')).toHaveLength(0);

    // Keyboard End is blocked; ArrowUp wraps to Colors cleanly and Enter filters (skipping custom bookmark & + Add bookmark).
    await user.click(filterTrigger());
    await user.keyboard('{End}');
    expect(filterTrigger().dataset.filter).toBe('all');
    await user.keyboard('{ArrowUp}{ArrowUp}{ArrowUp}{Enter}');
    await waitFor(() => expect([...listRows()].map((el) => (el as HTMLElement).dataset.recordId)).toEqual(['color-row']));
    expect(filterTrigger().dataset.filter).toBe('color');

    // Editing a record in Links Only from a URL to plain text removes it from Links Only and keeps it in Text.
    selectFooterFilter('link');
    await waitFor(() => expect([...listRows()].map((el) => (el as HTMLElement).dataset.recordId)).toEqual(['link-row']));
    fireEvent.contextMenu(row('link-row'));
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Note' }));
    const contentBox = await screen.findByRole('textbox', { name: 'Content' });
    fireEvent.change(contentBox, { target: { value: 'No longer a URL' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(listRows()).toHaveLength(0));
    selectFooterFilter('text');
    await waitFor(() => expect([...listRows()].map((el) => (el as HTMLElement).dataset.recordId).sort()).toEqual(['color-row', 'email-row', 'link-row', 'plain-row']));
  });

  it('prevents truncated plain summaries from rendering as links, preserves long link hosts, and skips favicons for ftp/bare-conflicting names', async () => {
    const truncatedPlainSummary = `https://multiline.example.com/${'a'.repeat(226)}`;
    expect([...truncatedPlainSummary].length).toBe(256);
    const truncatedTrueLink = `https://docs.example.com/wiki/Rust_(${'b'.repeat(220)}`;
    expect([...truncatedTrueLink].length).toBe(256);
    const paddedGapPlainSummary = `https://a.com\n${' '.repeat(242)}`;
    expect([...paddedGapPlainSummary].length).toBe(256);

    records = [
      { id: 'truncated-host', kind: 'text', textSubtype: 'link', text: '\u200b'.repeat(238) + 'https://example.co', date: '2026-12-02T10:06:00Z', isFavorite: false, isPinned: false },
      { id: 'truncated-plain', kind: 'text', text: truncatedPlainSummary, date: '2026-12-02T10:05:00Z', isFavorite: false, isPinned: false },
      { id: 'padded-gap-plain', kind: 'text', text: paddedGapPlainSummary, date: '2026-12-02T10:04:30Z', isFavorite: false, isPinned: false },
      { id: 'truncated-link', kind: 'text', textSubtype: 'link', text: truncatedTrueLink, date: '2026-12-02T10:04:00Z', isFavorite: false, isPinned: false },
      { id: 'ftp-link', kind: 'text', text: 'ftp://ftp.example.com/pub/archive.tar.gz', date: '2026-12-02T10:03:00Z', isFavorite: false, isPinned: false },
      { id: 'www-gh', kind: 'text', textSubtype: 'link', text: 'www.github.com/atheboron/nami', date: '2026-12-02T10:02:00Z', isFavorite: false, isPinned: false },
      { id: 'bare-gh', kind: 'text', text: 'github.com/atheboron/nami', date: '2026-12-02T10:01:30Z', isFavorite: false, isPinned: false },
      { id: 'mailto-row', kind: 'text', textSubtype: 'email', text: 'mailto:team@example.com', date: '2026-12-02T10:01:00Z', isFavorite: false, isPinned: false },
      { id: 'fallback-color', kind: 'text', textSubtype: 'color', text: 'color(unparsed-fallback)', date: '2026-12-02T10:00:45Z', isFavorite: false, isPinned: false },
      { id: 'pkg-ver', kind: 'text', text: 'react@19.3.1', date: '2026-12-02T10:00:30Z', isFavorite: false, isPinned: false },
      { id: 'readme-md', kind: 'text', text: 'README.md', date: '2026-12-02T10:00:00Z', isFavorite: false, isPinned: false },
    ];

    const original = bridge.invoke.getMockImplementation()!;
    const prefetchedHosts: string[] = [];
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_link_favicons_prefetch') {
        const hosts = (args as { hosts: string[] }).hosts;
        prefetchedHosts.push(...hosts);
        return { ready: [], missing: hosts };
      }
      return original(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(11));

    // Truncated plain multi-line summary (no backend textSubtype) stays plain Text, never Link.
    expect(row('truncated-plain').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('text');
    expect(row('truncated-plain').querySelector('.clipboard-link-host')).toBeNull();
    // 256-scalar padded summary from >16 KiB whitespace gap stays plain Text and trims trailing spaces cleanly.
    expect(row('padded-gap-plain').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('text');
    expect(row('padded-gap-plain').querySelector('.clipboard-link-host')).toBeNull();
    expect(row('padded-gap-plain').querySelector('.history-text-preview')?.textContent).toBe('https://a.com');

    // Backend-verified links keep their host highlight even when the missing suffix prevents favicon prefetch.
    expect(row('truncated-link').querySelector('.clipboard-link-host')?.textContent).toBe('docs.example.com');

    expect(row('truncated-host').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('link');
    expect(prefetchedHosts).not.toContain('example.co');

    // FTP uses the ordinary text icon without host styling or network requests.
    expect(row('ftp-link').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('text');
    expect(row('ftp-link').querySelector('.clipboard-row-icon svg.clipboard-row-icon-svg')).not.toBeNull();
    expect(row('ftp-link').querySelector('.clipboard-link-host')).toBeNull();
    expect(prefetchedHosts).not.toContain('ftp.example.com');
    expect(prefetchedHosts).not.toContain('multiline.example.com');
    expect(prefetchedHosts).not.toContain('a.com');

    // www.github.com prefetches its remote favicon (falling back to link icon on missing); bare github.com stays Text; mailto: uses modern email icon;
    // backend color subtype without parsed swatch falls back to Pipette color icon; README.md & react@19.3.1 stay Text.
    await waitFor(() => expect(prefetchedHosts).toEqual(['www.github.com']));
    await waitFor(() => expect(row('www-gh').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('link'));
    expect(row('www-gh').querySelector('.clipboard-link-host')?.textContent).toBe('www.github.com');
    expect(row('bare-gh').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('text');
    expect(row('bare-gh').querySelector('.clipboard-link-host')).toBeNull();
    expect(row('mailto-row').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('email');
    expect(row('mailto-row').querySelector('.clipboard-row-icon')?.getAttribute('data-email-provider')).toBeNull();
    expect(row('mailto-row').querySelector('.clipboard-row-icon img.clipboard-email-img')).not.toBeNull();
    expect(row('mailto-row').querySelector('.history-text-preview')?.textContent).toBe('mailto:team@example.com');
    expect(row('fallback-color').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('color');
    expect(row('fallback-color').querySelector('.clipboard-row-icon svg.clipboard-row-icon-svg')).not.toBeNull();
    expect(row('pkg-ver').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('text');
    expect(row('readme-md').querySelector('.clipboard-row-icon')?.getAttribute('data-icon-kind')).toBe('text');
  });

  it.each([
    ['link', 'https://example.com/docs', 'example.com'],
    ['email', 'mailto:team@example.com', 'team'],
    ['color', '#0ea5e9', null],
  ] as const)('keeps the %s list preview visible through long edge padding', (textSubtype, core, styled) => {
    const padding = '\u200b \r\n\t'.repeat(20_000);
    const { container } = render(
      <ClipboardTextPreview text={padding + core + padding} textSubtype={textSubtype} layout="list" className="history-text-preview" />,
    );
    const preview = container.querySelector('.history-text-preview')!;
    expect(preview.getAttribute('data-content-kind')).toBe(textSubtype);
    expect(preview.textContent?.length).toBe(core.length);
    expect(preview.textContent).toBe(core);
    expect(preview.querySelector('.clipboard-link-host')?.textContent ?? null).toBe(styled);
  });

  it('renders static single-img provider icons for mainstream emails, falls back for unknown domains, and ignores Link Previews toggle', async () => {
    records = [
      { id: 'em-gmail', kind: 'text', textSubtype: 'email', text: 'alice@gmail.com', date: '2026-12-02T11:06:00Z', isFavorite: false, isPinned: false },
      { id: 'em-icloud', kind: 'text', textSubtype: 'email', text: 'mailto:hello@icloud.com', date: '2026-12-02T11:05:00Z', isFavorite: false, isPinned: false },
      { id: 'em-outlook', kind: 'text', textSubtype: 'email', text: 'ops@HOTMAIL.COM', date: '2026-12-02T11:04:00Z', isFavorite: false, isPinned: false },
      { id: 'em-qq', kind: 'text', textSubtype: 'email', text: '123456@qq.com', date: '2026-12-02T11:03:00Z', isFavorite: false, isPinned: false },
      { id: 'em-netease-note', kind: 'text', textSubtype: 'email', title: 'Work Mail', text: 'user@163.com', date: '2026-12-02T11:02:00Z', isFavorite: false, isPinned: false },
      { id: 'em-fallback', kind: 'text', textSubtype: 'email', text: 'support@example.org', date: '2026-12-02T11:01:00Z', isFavorite: false, isPinned: false },
    ];
    bridge.snapshot.clipboardControls.linkPreviewEnabled = false;

    const original = bridge.invoke.getMockImplementation()!;
    let faviconCalls = 0;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_link_favicons_prefetch') {
        faviconCalls += 1;
        return { ready: [], missing: [] };
      }
      return original(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(6));

    const expectEmailRow = (id: string, provider: string | null) => {
      const icon = row(id).querySelector('.clipboard-row-icon');
      expect(icon?.getAttribute('data-icon-kind')).toBe('email');
      expect(icon?.getAttribute('data-email-provider')).toBe(provider);
      expect(icon?.querySelector('svg')).toBeNull();
      const img = icon?.querySelector('img.clipboard-email-img');
      expect(img).not.toBeNull();
      expect(img?.classList.contains('clipboard-email-badge')).toBe(false);
    };

    expectEmailRow('em-gmail', 'gmail');
    expectEmailRow('em-icloud', 'icloud');
    expectEmailRow('em-outlook', 'outlook');
    expectEmailRow('em-qq', 'qq');
    expectEmailRow('em-netease-note', 'netease');
    expectEmailRow('em-fallback', null);
    expect(faviconCalls).toBe(0);
  });

  it('resets favicon session cache with bumped epoch on clipboard_cache_cleared and hibernates favicon cache after 20s hidden', async () => {
    records = [
      { id: 'link-docs', kind: 'text', textSubtype: 'link', text: 'https://docs.rs/tauri/latest/tauri/', date: '2026-12-02T12:00:00Z', isFavorite: false, isPinned: false },
      { id: 'link-missing', kind: 'text', textSubtype: 'link', text: 'https://missing.example.org/post', date: '2026-12-02T11:59:00Z', isFavorite: false, isPinned: false },
    ];
    let prefetchCount = 0;
    const prefetchedBatches: string[][] = [];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_link_favicons_prefetch') {
        prefetchCount += 1;
        const hosts = (args as { hosts: string[] }).hosts;
        prefetchedBatches.push(hosts);
        return {
          ready: hosts.filter((h) => h === 'docs.rs'),
          missing: hosts.filter((h) => h !== 'docs.rs'),
        };
      }
      return original(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(prefetchCount).toBe(1));
    await waitFor(() => expect(row('link-docs').querySelector('img.clipboard-favicon-img')).not.toBeNull());
    const initialSrc = row('link-docs').querySelector('img.clipboard-favicon-img')?.getAttribute('src') ?? '';

    // Receiving clipboard_cache_cleared bumps the favicon epoch and refetches instead of getting stuck on deleted cache.
    await emit('clipboard_cache_cleared', null);
    await waitFor(() => expect(prefetchCount).toBe(2));
    await waitFor(() => {
      const nextSrc = row('link-docs').querySelector('img.clipboard-favicon-img')?.getAttribute('src') ?? '';
      expect(nextSrc).not.toBe(initialSrc);
      expect(nextSrc).toContain('?v=');
    });

    // Both cached icons and negative entries survive a short hibernation.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      bridge.snapshot = {
        ...bridge.snapshot,
        window: { ...bridge.snapshot.window, clipboardVisible: false },
      };
      await emit('window_state', bridge.snapshot.window);
      await act(async () => { vi.advanceTimersByTime(20_100); });

      bridge.snapshot = {
        ...bridge.snapshot,
        window: { ...bridge.snapshot.window, clipboardVisible: true },
      };
      await emit('window_state', bridge.snapshot.window);
      await act(async () => { vi.advanceTimersByTime(120); });
      expect(prefetchCount).toBe(2);
      expect(row('link-docs').querySelector('img.clipboard-favicon-img')).not.toBeNull();

      await emit('window_state', { ...bridge.snapshot.window, clipboardVisible: false });
      await act(async () => { await vi.advanceTimersByTimeAsync(15 * 60_000); });
      await emit('window_state', { ...bridge.snapshot.window, clipboardVisible: true });
      await act(async () => { await vi.advanceTimersByTimeAsync(120); });
      expect(prefetchCount).toBe(3);
      expect(prefetchedBatches[2]).toEqual(['missing.example.org']);
      expect(row('link-docs').querySelector('img.clipboard-favicon-img')).not.toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('swallows outside clicks on the context menu without pasting another row and restores focus to the triggering row', async () => {
    const user = userEvent.setup();
    records = [
      { id: 'first', kind: 'text', text: 'First row', date: '2026-12-02T12:00:00Z', isFavorite: false, isPinned: false },
      { id: 'second', kind: 'text', text: 'Second row', date: '2026-12-02T11:59:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    fireEvent.contextMenu(row('first'), { clientX: 40, clientY: 60 });
    expect(screen.getByRole('menu', { name: 'Actions' })).toBeTruthy();

    // Clicking outside onto another row dismisses the menu without triggering paste.
    const secondButton = row('second').querySelector<HTMLButtonElement>('.history-row-select')!;
    await user.click(secondButton);
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    expect(calls('clipboard_record_use')).toHaveLength(0);

    // Focus returns to the triggering row instead of falling back to document.body.
    await flushFrames();
    expect(document.activeElement).toBe(row('first').querySelector('.history-row-select'));

    // The next click pastes normally.
    await user.click(secondButton);
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(1));
    expect(calls('clipboard_record_use')[0]?.[1]).toEqual({ recordId: 'second', action: 'activate' });
  });

  it('syncs the locked detail pane to the newly focused record when switching filters via the toolbar dropdown', async () => {
    const user = userEvent.setup();
    records = [
      { id: 'text-top', kind: 'text', text: 'Top text', date: '2026-12-02T12:05:00Z', isFavorite: false, isPinned: false },
      { id: 'img-1', kind: 'image', text: '', date: '2026-12-02T12:04:00Z', isFavorite: false, isPinned: false },
      { id: 'img-2', kind: 'image', text: '', date: '2026-12-02T12:03:00Z', isFavorite: false, isPinned: false },
    ];
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'img-2';
    bridge.snapshot.window.recordsBrowsing = false;
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));

    const selectsBefore = calls('clipboard_details_select').length;
    await user.click(filterTrigger());
    const popover = screen.getByRole('dialog', { name: 'Filter records' });
    await user.click(within(popover).getByRole('option', { name: 'Images' }));

    await waitFor(() => expect(calls('clipboard_details_select').length).toBeGreaterThan(selectsBefore));
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'img-1', browsing: true });
  });

  it('dismisses the dialog delete confirm when clicking outside on the backdrop and keeps long link tails compact', async () => {
    records = [
      {
        id: 'fav-link',
        kind: 'text',
        textSubtype: 'link',
        text: 'https://github.com/atheboron/nami/blob/main/docs/architecture/clipboard-design-guide',
        date: '2026-12-02T12:00:00Z',
        isFavorite: true,
        bookmarkId: 'bm-1',
        isPinned: true,
      },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));

    const linkRow = row('fav-link');
    const middleWrap = linkRow.querySelector<HTMLElement>('.clipboard-row-middle-truncate')!;
    expect(middleWrap.children).toHaveLength(2);
    expect(linkRow.querySelector('.clipboard-row-truncate-start .clipboard-link-host')?.textContent).toBe('github.com');
    const tailText = linkRow.querySelector('.clipboard-row-truncate-end')?.textContent ?? '';
    expect(tailText.length).toBeGreaterThan(0);
    expect(tailText.length).toBeLessThanOrEqual(11);

    fireEvent.contextMenu(linkRow);
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Delete' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    vi.spyOn(dialog, 'getBoundingClientRect').mockReturnValue({
      x: 100, y: 120, left: 100, top: 120, right: 420, bottom: 240, width: 320, height: 120, toJSON: () => ({}),
    });

    // Clicking inside the dialog card or right-clicking the backdrop keeps the confirm open.
    fireEvent.pointerDown(dialog, { button: 0, clientX: 200, clientY: 180 });
    expect(screen.queryByRole('alertdialog')).toBe(dialog);
    fireEvent.pointerDown(dialog, { button: 2, clientX: 10, clientY: 10 });
    expect(screen.queryByRole('alertdialog')).toBe(dialog);

    // Primary click outside the dialog rect cancels cleanly without deleting.
    fireEvent.pointerDown(dialog, { button: 0, clientX: 10, clientY: 10 });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('clipboard_record_update')).toHaveLength(0);
  });

  it('shares a single IntersectionObserver and resize listener across multiple image and file rows', async () => {
    records = [
      { id: 'img-a', kind: 'image', text: '', date: '2026-12-02T12:04:00Z', isFavorite: false, isPinned: false },
      { id: 'img-b', kind: 'image', text: '', date: '2026-12-02T12:03:00Z', isFavorite: false, isPinned: false },
      { id: 'file-a', kind: 'files', text: JSON.stringify(['/tmp/a.txt']), date: '2026-12-02T12:02:00Z', isFavorite: false, isPinned: false },
      { id: 'file-b', kind: 'files', text: JSON.stringify(['/tmp/b.txt']), date: '2026-12-02T12:01:00Z', isFavorite: false, isPinned: false },
    ];
    const previousObserver = globalThis.IntersectionObserver;
    let ctorCount = 0;
    let observerCallback: IntersectionObserverCallback | null = null;
    const observed = new Set<Element>();
    const unobserve = vi.fn((el: Element) => { observed.delete(el); });
    const disconnect = vi.fn(() => { observed.clear(); });
    vi.stubGlobal('IntersectionObserver', class {
      constructor(callback: IntersectionObserverCallback) {
        ctorCount += 1;
        observerCallback = callback;
      }
      observe(el: Element) { observed.add(el); }
      unobserve = unobserve;
      disconnect = disconnect;
    });
    const addListenerSpy = vi.spyOn(window, 'addEventListener');
    try {
      const view = await mount('clipboard');
      await waitFor(() => expect(listRows()).toHaveLength(4));

      // All 4 media rows share a single IntersectionObserver instance.
      expect(ctorCount).toBe(1);
      expect(observed.size).toBe(4);

      const resizeAddsBefore = addListenerSpy.mock.calls.filter(([type]) => type === 'resize').length;
      const imgTargetA = row('img-a').querySelector('.clipboard-image-preview')!;
      const imgTargetB = row('img-b').querySelector('.clipboard-image-preview')!;
      const fileTargetA = row('file-a').querySelector('.clipboard-media')!;

      // Intersecting only img-a and img-b activates both images while registering only ONE shared resize listener.
      act(() => {
        observerCallback?.([
          { target: imgTargetA, isIntersecting: true },
          { target: imgTargetB, isIntersecting: true },
        ] as unknown as IntersectionObserverEntry[], {} as IntersectionObserver);
      });
      await waitFor(() => expect(row('img-a').querySelector('img')).toBeTruthy());
      expect(row('img-b').querySelector('img')).toBeTruthy();
      expect(calls('clipboard_files')).toHaveLength(0);
      const resizeAddsAfter = addListenerSpy.mock.calls.filter(([type]) => type === 'resize').length;
      expect(resizeAddsAfter - resizeAddsBefore).toBe(1);

      // Intersecting file-a loads only file-a and unobserves it without disconnecting the shared observer.
      act(() => {
        observerCallback?.([{ target: fileTargetA, isIntersecting: true }] as unknown as IntersectionObserverEntry[], {} as IntersectionObserver);
      });
      await waitFor(() => expect(calls('clipboard_files')).toHaveLength(1));
      expect(calls('clipboard_files')[0]?.[1]).toEqual({ recordId: 'file-a' });
      expect(unobserve).toHaveBeenCalledWith(fileTargetA);
      expect(disconnect).not.toHaveBeenCalled();

      view.unmount();
      expect(disconnect).toHaveBeenCalledTimes(1);
    } finally {
      addListenerSpy.mockRestore();
      vi.stubGlobal('IntersectionObserver', previousObserver);
    }
  });

  it('preserves the HistoryFooter DOM node across recordsSession increments while resetting popovers', async () => {
    const user = userEvent.setup();
    records = [{ id: 'row-1', kind: 'text', text: 'Alpha', date: '2026-12-02T12:00:00Z', isFavorite: false, isPinned: false }];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));

    const footerBefore = document.querySelector<HTMLElement>('footer.history-footer');
    expect(footerBefore).toBeTruthy();

    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();

    await windowState({ recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1, clipboardVisible: true });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull());
    expect(document.querySelector('footer.history-footer')).toBe(footerBefore);
  });

  it('keeps ClipboardEditor open on scrim right-click and lets filter/shortcut popovers focus the search input on first click', async () => {
    const user = userEvent.setup();
    records = [{ id: 'row-1', kind: 'text', text: 'Alpha note body', date: '2026-12-02T12:00:00Z', isFavorite: false, isPinned: false }];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));

    // Clicking the search input while the filter dropdown is open closes the dropdown AND focuses the search input.
    const searchInput = screen.getByRole('searchbox', { name: 'Search clipboard' });
    await user.click(filterTrigger());
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    await user.click(searchInput);
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    expect(document.activeElement).toBe(searchInput);

    // Same for HotKey popover: clicking search input closes it and focuses search cleanly.
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    await user.click(searchInput);
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
    expect(document.activeElement).toBe(searchInput);

    // Opening ClipboardEditor and right-clicking its backdrop must NOT close it; primary click still closes it.
    fireEvent.contextMenu(row('row-1'));
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Note' }));
    const editorDialog = await screen.findByRole('dialog', { name: 'Note' });
    const layer = editorDialog.closest<HTMLElement>('.clipboard-editor-layer')!;
    fireEvent.pointerDown(layer, { button: 2 });
    expect(document.querySelector('.clipboard-editor-layer.closing')).toBeNull();
    expect(screen.getByRole('dialog', { name: 'Note' })).toBe(editorDialog);

    fireEvent.pointerDown(layer, { button: 0 });
    expect(layer.classList.contains('closing')).toBe(true);
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull());
  });

  it('truncates long note previews on a valid UTF-16 surrogate boundary and expands text notes in non-native preview', () => {
    const emojiAt256 = `${'a'.repeat(255)}🚀tail`;
    const record: ClipboardRecord = {
      id: 'note-surrogate',
      kind: 'text',
      title: 'Emoji note',
      text: emojiAt256,
      date: '2026-12-02T12:00:00Z',
      isFavorite: false,
      isPinned: false,
    };
    const { container, rerender } = render(<ClipboardNotePreview record={record} revealed native={false} />);
    const body = container.querySelector<HTMLElement>('.clipboard-record-body')!;
    expect(body.dataset.revealed).toBe('true');
    const previewText = container.querySelector('.clipboard-note-text')?.textContent ?? '';
    expect(previewText).toBe(`${'a'.repeat(255)}🚀`);
    // Must not leave an unpaired high surrogate at the boundary.
    const lastChar = previewText.charCodeAt(previewText.length - 1);
    expect(lastChar < 0xd800 || lastChar > 0xdbff).toBe(true);

    rerender(<ClipboardNotePreview record={{ ...record, text: `${'a'.repeat(4095)}🚀tail` }} revealed native={false} />);
    const cappedText = container.querySelector('.clipboard-note-text')?.textContent ?? '';
    expect(cappedText).toBe('a'.repeat(256));
  });

  it('allows right-click passthrough outside ShortcutsPopover and restricts isEditableOutsideTarget to editable text controls', async () => {
    const user = userEvent.setup();
    records = [{ id: 'row-1', kind: 'text', text: 'Alpha row', date: '2026-12-02T12:00:00Z', isFavorite: false, isPinned: false }];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));

    // Right-clicking a record while HotKey popover is open closes the popover without swallowing the context menu event.
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    const targetRow = row('row-1');
    const rightDown = new PointerEvent('pointerdown', { bubbles: true, cancelable: true, button: 2 });
    targetRow.dispatchEvent(rightDown);
    expect(rightDown.defaultPrevented).toBe(false);
    const contextEv = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 });
    targetRow.dispatchEvent(contextEv);
    expect(await screen.findByRole('menu', { name: 'Actions' })).toBeTruthy();

    // isEditableOutsideTarget distinguishes editable text fields from checkboxes/radios/ranges/readonly/disabled/inert controls.
    const host = document.createElement('div');
    host.innerHTML = `
      <input id="t-text" type="text" />
      <input id="t-search" type="search" />
      <input id="t-readonly" type="text" readonly />
      <input id="t-disabled" type="text" disabled />
      <input id="t-checkbox" type="checkbox" />
      <input id="t-radio" type="radio" />
      <input id="t-range" type="range" />
      <input id="t-button" type="button" value="x" />
      <textarea id="t-area"></textarea>
      <textarea id="t-area-ro" readonly></textarea>
      <div id="t-ce-true" contenteditable="true"></div>
      <div id="t-ce-empty" contenteditable=""></div>
      <div id="t-ce-plain" contenteditable="plaintext-only"></div>
      <div id="t-ce-false" contenteditable="false"></div>
      <div id="t-ce-invalid" contenteditable="invalid"></div>
      <fieldset disabled><input id="t-fieldset-disabled" type="text" /></fieldset>
      <div inert><input id="t-inert" type="text" /></div>
    `;
    document.body.append(host);
    try {
      expect(isEditableOutsideTarget(host.querySelector('#t-text'))).toBe(true);
      expect(isEditableOutsideTarget(host.querySelector('#t-search'))).toBe(true);
      expect(isEditableOutsideTarget(host.querySelector('#t-area'))).toBe(true);
      expect(isEditableOutsideTarget(host.querySelector('#t-ce-true'))).toBe(true);
      expect(isEditableOutsideTarget(host.querySelector('#t-ce-empty'))).toBe(true);
      expect(isEditableOutsideTarget(host.querySelector('#t-ce-plain'))).toBe(true);
      expect(isEditableOutsideTarget(host.querySelector('#t-readonly'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-disabled'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-fieldset-disabled'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-checkbox'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-radio'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-range'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-button'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-area-ro'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-ce-false'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-ce-invalid'))).toBe(false);
      expect(isEditableOutsideTarget(host.querySelector('#t-inert'))).toBe(false);
    } finally {
      host.remove();
    }
  });

  it('swallows trailing click outside popovers even when mouseup drifts to a child or sibling inside the same row button', async () => {
    const user = userEvent.setup();
    records = [
      { id: 'link-row', kind: 'text', textSubtype: 'link', text: 'https://github.com/atheboron/nami', date: '2026-12-02T12:01:00Z', isFavorite: false, isPinned: false },
      { id: 'other-row', kind: 'text', text: 'Second row', date: '2026-12-02T12:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    // Case 1: pointerdown on sibling span (host), mouseup drifts onto sibling span (rest), click fires on common button ancestor.
    await user.click(screen.getByRole('button', { name: 'Filter records: All' }));
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    const rowBtn = row('link-row').querySelector<HTMLButtonElement>('.history-row-select')!;
    const hostSpan = rowBtn.querySelector<HTMLElement>('.clipboard-link-host')!;
    const restSpan = rowBtn.querySelector<HTMLElement>('.clipboard-link-rest')!;
    fireEvent.pointerDown(hostSpan, { button: 0 });
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    fireEvent.mouseUp(restSpan, { button: 0 });
    fireEvent.click(rowBtn, { button: 0 });
    expect(calls('clipboard_record_use')).toHaveLength(0);

    // Case 2: pointerdown on button itself, mouseup drifts onto descendant span inside button, click fires on button.
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    fireEvent.pointerDown(rowBtn, { button: 0 });
    fireEvent.mouseUp(restSpan, { button: 0 });
    fireEvent.click(rowBtn, { button: 0 });
    expect(calls('clipboard_record_use')).toHaveLength(0);

    // Case 3: synthetic click on a totally unrelated row is NOT swallowed.
    await user.click(screen.getByRole('button', { name: 'Filter records: All' }));
    fireEvent.pointerDown(hostSpan, { button: 0 });
    const otherBtn = row('other-row').querySelector<HTMLButtonElement>('.history-row-select')!;
    fireEvent.click(otherBtn, { button: 0 });
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(1));
  });

  it('traps Tab focus inside non-scoped delete confirm dialog and swallows trailing scrim click-through', async () => {
    records = [
      { id: 'fav-1', kind: 'text', text: 'Protected row', date: '2026-12-02T12:01:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: true },
      { id: 'plain-2', kind: 'text', text: 'Underlying row', date: '2026-12-02T12:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    clickRowMenu('fav-1', 'Delete');
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    expect(dialog.tagName).toBe('DIALOG');
    expect(dialog.getAttribute('tabindex')).toBe('-1');
    const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
    const confirm = within(dialog).getByRole('button', { name: 'Delete' });

    // Forward Tab from last button wraps to first; Shift+Tab from first wraps to last.
    confirm.focus();
    fireEvent.keyDown(window, { key: 'Tab' });
    expect(document.activeElement).toBe(cancel);
    fireEvent.keyDown(window, { key: 'Tab', shiftKey: true });
    expect(document.activeElement).toBe(confirm);

    // Clicking backdrop on pointerdown unmounts the dialog and swallows trailing mouseup/click on underlying rows.
    vi.spyOn(dialog, 'getBoundingClientRect').mockReturnValue({
      x: 100, y: 120, left: 100, top: 120, right: 420, bottom: 240, width: 320, height: 120, toJSON: () => ({}),
    });
    const underlyingSelect = row('plain-2').querySelector<HTMLButtonElement>('.history-row-select')!;
    fireEvent.pointerDown(dialog, { button: 0, clientX: 10, clientY: 10 });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    fireEvent.mouseUp(underlyingSelect, { button: 0 });
    fireEvent.click(underlyingSelect, { button: 0 });
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('keeps noted image rows collapsed on the note title in the list and never mounts inline image media', () => {
    vi.useFakeTimers();
    try {
      const record: ClipboardRecord = {
        id: 'noted-lazy-img',
        kind: 'image',
        title: 'Lazy Image Note',
        text: '',
        date: '2026-12-02T12:00:00Z',
        isFavorite: false,
        isPinned: false,
      };
      const view = render(<ClipboardNotePreview record={record} revealed={false} native />);
      expect(view.container.querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('false');
      expect(view.container.querySelector('.clipboard-note-title-text')?.textContent).toBe('Lazy Image Note');
      expect(view.container.querySelector('.clipboard-image-preview')).toBeNull();
      expect(view.container.querySelector('img')).toBeNull();

      view.rerender(<ClipboardNotePreview record={record} revealed native />);
      expect(view.container.querySelector('.clipboard-record-body')?.getAttribute('data-revealed')).toBe('false');
      expect(view.container.querySelector('.clipboard-note-title-text')?.textContent).toBe('Lazy Image Note');
      expect(view.container.querySelector('.clipboard-record-tray')).toBeNull();
      expect(view.container.querySelector('.clipboard-image-preview')).toBeNull();
      expect(view.container.querySelector('img')).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
      view.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it('disables text selection across .history-panel while preserving selectable search and note editor inputs', () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    expect(stylesCss).toMatch(/\.history-panel\s*\{[^}]*user-select:\s*none;\s*-webkit-user-select:\s*none;/);
    expect(stylesCss).toMatch(/\.history-search input\s*\{[^}]*user-select:\s*text;\s*-webkit-user-select:\s*text;/);
    expect(clipboardCss).toMatch(/\.clipboard-editor input,\s*\.clipboard-editor textarea\s*\{[^}]*user-select:\s*text;\s*-webkit-user-select:\s*text;/);
    expect(clipboardCss).not.toMatch(/--clipboard-note-title-color\s*:/);
    expect(clipboardCss).toMatch(/\.clipboard-note-title-text\s*\{[^}]*color:\s*var\(--clipboard-note-title-color\);[^}]*font-weight:\s*600;/);
    expect(clipboardCss).not.toMatch(/\.clipboard-note-title-text\s*\{[^}]*(?:'New York'|font-style:\s*italic)/);
    expect(clipboardCss).toMatch(/\.clipboard-note-files\s+\.clipboard-file\s*\{\s*gap:\s*0;\s*\}/);
    expect(clipboardCss).not.toMatch(/\.clipboard-record-tray/);
    expect(clipboardCss).not.toMatch(/\.history-row\[data-note-revealed\]/);
    expect(clipboardCss).not.toMatch(/\.history-row\[data-bookmarked=true\]::before/);
    expect(clipboardCss).toMatch(/\.clipboard-panel \.history-row-select\s*\{[^}]*display:\s*flex;[^}]*align-items:\s*center;[^}]*gap:\s*6px;/);
    expect(clipboardCss).toMatch(/\.clipboard-row-bookmark\s*\{[^}]*color:\s*var\(--row-bookmark-color,\s*var\(--record-favorite-color\)\);/);
    expect(clipboardCss).toMatch(/\.clipboard-row-bookmark\s*>\s*\.history-symbol\s*\{[^}]*width:\s*13px;\s*height:\s*13px;/);
    expect(clipboardCss).toMatch(/\.clipboard-file-count-badge\s*\{[^}]*width:\s*22px;\s*height:\s*22px;[^}]*color:\s*hsl\(var\(--primary-foreground\)\);[^}]*font-weight:\s*700;/);
    expect(clipboardCss).toMatch(/\.clipboard-file-count-badge::before\s*\{[^}]*background:\s*hsl\(var\(--selection\)\);[^}]*mask:\s*url\("data:image\/svg\+xml,[^"]*rect x='1' y='4\.8'/);
    expect(clipboardCss).not.toMatch(/\.clipboard-file-count-badge[^{]*\{[^}]*(?:box-shadow:|background:\s*hsl\(var\(--primary\)\))/);
  });

  it('renders dedicated SVG icons for all refined plain-text visual subtypes in the list', async () => {
    records = [
      { id: 'r-md', kind: 'text', text: '# Release\n\n- **Bold** item\n- [Docs](https://example.com)', date: '2026-12-02T12:10:00Z', isFavorite: false, isPinned: false },
      { id: 'r-table', kind: 'text', text: 'Name\tRole\tCity\nAlice\tDev\tShanghai', date: '2026-12-02T12:09:00Z', isFavorite: false, isPinned: false },
      { id: 'r-ip', kind: 'text', text: '10.0.0.0/24', date: '2026-12-02T12:07:00Z', isFavorite: false, isPinned: false },
      { id: 'r-id', kind: 'text', text: '550e8400-e29b-41d4-a716-446655440000', date: '2026-12-02T12:06:00Z', isFavorite: false, isPinned: false },
      { id: 'r-num', kind: 'text', text: '0x1A_2B', date: '2026-12-02T12:05:00Z', isFavorite: false, isPinned: false },
      { id: 'r-path', kind: 'text', text: '~/Documents/notes.md', date: '2026-12-02T12:04:00Z', isFavorite: false, isPinned: false },
      { id: 'r-ftp', kind: 'text', text: 'ftp://ftp.example.com/pub/release.tar.gz', date: '2026-12-02T12:03:30Z', isFavorite: false, isPinned: false },
      { id: 'r-ftps', kind: 'text', text: 'ftps://files.example.org/backup', date: '2026-12-02T12:03:15Z', isFavorite: false, isPinned: false },
      { id: 'r-curl', kind: 'text', text: 'curl -X POST https://api.example.test/v1/orders -H "Accept: application/json"', date: '2026-12-02T12:03:00Z', isFavorite: false, isPinned: false },
      { id: 'r-svg', kind: 'text', text: '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>', date: '2026-12-02T12:02:00Z', isFavorite: false, isPinned: false },
      { id: 'r-chmod', kind: 'text', text: 'chmod 755 deploy.sh', date: '2026-12-02T12:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(11));

    const expected: Array<[string, string]> = [
      ['r-md', 'markdown'],
      ['r-table', 'table'],
      ['r-ip', 'ip'],
      ['r-id', 'id'],
      ['r-num', 'number'],
      ['r-path', 'filePath'],
      ['r-ftp', 'text'],
      ['r-ftps', 'text'],
      ['r-curl', 'curl'],
      ['r-svg', 'imageData'],
      ['r-chmod', 'terminal'],
    ];
    for (const [id, iconKind] of expected) {
      const icon = row(id).querySelector('.clipboard-row-icon');
      expect(icon?.getAttribute('data-icon-kind'), id).toBe(iconKind);
      expect(icon?.querySelector('svg.clipboard-row-icon-svg'), id).not.toBeNull();
    }
  });

  it('renders trailing bookmark.fill icons on bookmarked rows across All, pinned, and Bookmarks views', async () => {
    records = [
      { id: 'pin-fav', kind: 'text', text: 'Pinned bookmark', date: '2026-12-06T09:00:00Z', isPinned: true, isFavorite: true, bookmarkId: 'bm-1' },
      { id: 'ord-fav', kind: 'text', text: 'Ordinary bookmark', date: '2026-12-06T08:00:00Z', isPinned: false, isFavorite: true, bookmarkId: 'bm-1' },
      { id: 'ord-plain', kind: 'text', text: 'Plain item', date: '2026-12-06T07:00:00Z', isPinned: false, isFavorite: false, bookmarkId: null },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));
    expect(row('pin-fav').getAttribute('data-bookmarked')).toBe('true');
    expect(row('pin-fav').querySelector('.clipboard-row-bookmark [data-symbol="bookmark.fill"]')).toBeTruthy();
    expect(row('ord-fav').getAttribute('data-bookmarked')).toBe('true');
    expect(row('ord-fav').querySelector('.clipboard-row-bookmark [data-symbol="bookmark.fill"]')).toBeTruthy();
    expect(row('ord-plain').getAttribute('data-bookmarked')).toBeNull();
    expect(row('ord-plain').querySelector('.clipboard-row-bookmark')).toBeNull();

    selectFooterFilter('bookmark:bm-1');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    expect(row('pin-fav').getAttribute('data-bookmarked')).toBe('true');
    expect(row('pin-fav').querySelector('.clipboard-row-bookmark [data-symbol="bookmark.fill"]')).toBeTruthy();
    expect(row('ord-fav').getAttribute('data-bookmarked')).toBe('true');
    expect(row('ord-fav').querySelector('.clipboard-row-bookmark [data-symbol="bookmark.fill"]')).toBeTruthy();
  });

  it('mirrors the details toggle chevron direction for left and right detail placement', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));
    const button = () => document.querySelector<HTMLButtonElement>('.records-details')!;
    const iconName = () => button().querySelector<HTMLElement>('.history-symbol')?.dataset.symbol;

    // Default right placement: closed shows chevron.right, open shows chevron.left.
    expect(button().dataset.detailSide).toBe('right');
    expect(iconName()).toBe('chevron.right');

    await windowState({ clipboardVisible: true, clipboardDetailVisible: true, clipboardDetailId: 'first', clipboardDetailSide: 'right' });
    await waitFor(() => expect(iconName()).toBe('chevron.left'));

    // Left placement: closed telegraphs chevron.left, open collapses back with chevron.right.
    await windowState({ clipboardVisible: true, clipboardDetailVisible: false, clipboardDetailSide: 'left' });
    await waitFor(() => {
      expect(button().dataset.detailSide).toBe('left');
      expect(iconName()).toBe('chevron.left');
    });

    await windowState({ clipboardVisible: true, clipboardDetailVisible: true, clipboardDetailId: 'first', clipboardDetailSide: 'left' });
    await waitFor(() => expect(iconName()).toBe('chevron.right'));
  });

  it('shows the no-content-types empty state message when capture is enabled with all recording types disabled', async () => {
    records = [];
    bridge.snapshot.clipboardCaptureEnabled = true;
    bridge.snapshot.clipboardRecordingTypes = { text: false, image: false, files: false };
    await mount('clipboard');

    const empty = await screen.findByRole('status');
    expect(empty.textContent).toContain('No content types selected. New copies won’t be recorded');
    expect(empty.textContent).not.toContain('Copied text, images, and files will appear here');

    await emit('clipboard_recording_types_changed', { text: true, image: false, files: false });
    await waitFor(() => expect(screen.getByRole('status').textContent).toContain('Copied text, images, and files will appear here'));

    await emit('clipboard_recording_types_changed', { text: false, image: false, files: false });
    await waitFor(() => expect(screen.getByRole('status').textContent).toContain('No content types selected. New copies won’t be recorded'));
  });

  it('shows a non-overlapping paused-recording banner above non-empty history and resumes recording on click (real CSS)', async () => {
    const style = document.createElement('style');
    style.textContent = `${readFileSync('src/styles.css', 'utf8')}\n${readFileSync('src/clipboard/clipboard.css', 'utf8')}`;
    document.head.appendChild(style);
    try {
      bridge.snapshot.clipboardCaptureEnabled = false;
      const view = await mount('clipboard');
      await waitFor(() => expect(listRows().length).toBeGreaterThan(0));

      const banner = document.querySelector<HTMLElement>('.history-paused-banner');
      expect(banner).toBeTruthy();
      const statusText = within(banner!).getByRole('status');
      expect(statusText.textContent).toBe('Clipboard recording is paused');
      const bannerStyle = getComputedStyle(banner!);
      expect(bannerStyle.display).toBe('flex');
      expect(bannerStyle.alignItems).toBe('center');
      expect(bannerStyle.gap).toBe('8px');
      const viewport = document.querySelector<HTMLElement>('.clipboard-panel .history-viewport')!;
      expect(getComputedStyle(viewport).top).toBe('82px');

      const resumeBtn = within(banner!).getByRole('button', { name: 'Resume Recording' });
      expect(resumeBtn.closest('[role="status"]')).toBeNull();
      fireEvent.click(resumeBtn);
      await waitFor(() => expect(calls('clipboard_capture_set').at(-1)?.[1]).toEqual({ enabled: true }));

      bridge.snapshot.clipboardCaptureEnabled = true;
      await act(async () => { emit('clipboard_capture_changed', true); });
      await waitFor(() => expect(document.querySelector('.history-paused-banner')).toBeNull());
      expect(getComputedStyle(viewport).top).toBe('48px');
      view.unmount();
    } finally {
      style.remove();
    }
  });

  it('closes directly on Esc/backdrop/Cancel even when dirty, renders feedback toast outside inert section with 1.25s/2.5s timings, and keeps Resume Recording outside role="status"', async () => {
    records = [{ ...records[0], id: 'dirty-1', text: 'Original body' }];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));

    // UX-13: row activation button does not declare aria-haspopup="menu".
    const rowButton = row('dirty-1').querySelector<HTMLButtonElement>('.history-row-select')!;
    expect(rowButton.getAttribute('aria-haspopup')).toBeNull();

    // Editor Esc, backdrop pointerDown, and Cancel all close immediately without Save changes? confirm.
    fireEvent.contextMenu(row('dirty-1'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const dialog = await screen.findByRole('dialog', { name: 'Note' });
    const titleInput = within(dialog).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    fireEvent.change(titleInput, { target: { value: 'Unsaved note' } });

    const layer = dialog.closest<HTMLElement>('.clipboard-editor-layer')!;
    fireEvent.pointerDown(layer, { button: 0 });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('records_navigation_resolve')).toHaveLength(0);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    fireEvent.contextMenu(row('dirty-1'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const dialog2 = await screen.findByRole('dialog', { name: 'Note' });
    const titleInput2 = within(dialog2).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    fireEvent.change(titleInput2, { target: { value: 'Unsaved note 2' } });
    fireEvent.keyDown(titleInput2, { key: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update')).toHaveLength(0);
    expect(calls('records_navigation_resolve')).toHaveLength(0);

    // Feedback toast sits outside inert .clipboard-panel so editor Save announcement stays audible and undimmed.
    fireEvent.contextMenu(row('dirty-1'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const dialog3 = await screen.findByRole('dialog', { name: 'Note' });
    const titleInput3 = within(dialog3).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    fireEvent.change(titleInput3, { target: { value: 'Saved note' } });
    fireEvent.submit(dialog3);
    const toast = await waitFor(() => {
      const el = document.querySelector<HTMLElement>('.clipboard-feedback-toast');
      expect(el).toBeTruthy();
      return el!;
    });
    expect(toast).toBeTruthy();
    expect(toast.closest('[inert]')).toBeNull();
    expect(toast.parentElement?.getAttribute('aria-live')).toBe('polite');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    // UX-18: Resume Recording button stays outside the role="status" live region.
    records = [];
    bridge.snapshot.clipboardCaptureEnabled = false;
    await emit('clipboard_capture_changed', false);
    await emit('clipboard_changed', 10);
    const status = await screen.findByRole('status');
    const resumeBtn = screen.getByRole('button', { name: 'Resume Recording' });
    expect(status.contains(resumeBtn)).toBe(false);
    expect(status.textContent).toContain('Clipboard recording is paused');
  });

  it('resolves records_navigation_requested cleanly if received while ClipboardEditor is closing or saving', async () => {
    records = [{ ...records[0], id: 'race-1', text: 'Race body' }];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));

    // 1) Navigation requested while closing animation is in flight resolves without reopening alertdialog.
    fireEvent.contextMenu(row('race-1'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const dialog1 = await screen.findByRole('dialog', { name: 'Note' });
    const title1 = within(dialog1).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    fireEvent.change(title1, { target: { value: 'Cancelled draft' } });
    fireEvent.click(within(dialog1).getByRole('button', { name: 'Cancel' }));
    expect(dialog1.parentElement?.classList.contains('closing')).toBe(true);
    await emit('records_navigation_requested', null);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(calls('records_navigation_resolve').at(-1)?.[1]).toEqual({ proceed: true }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    // 2) Navigation requested while save is in flight resolves proceed: true once save succeeds.
    let finishSave: (() => void) | null = null;
    const origInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name, args) => {
      if (name === 'clipboard_record_update') return new Promise<void>((resolve) => { finishSave = resolve; });
      return origInvoke(name, args);
    });
    fireEvent.contextMenu(row('race-1'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const dialog2 = await screen.findByRole('dialog', { name: 'Note' });
    const title2 = within(dialog2).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    fireEvent.change(title2, { target: { value: 'Saving draft' } });
    fireEvent.click(within(dialog2).getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(finishSave).not.toBeNull());
    await emit('records_navigation_requested', null);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await act(async () => { finishSave?.(); });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('records_navigation_resolve').at(-1)?.[1]).toEqual({ proceed: true });
  });

  it('coalesces rapid hover mouseMove detail previews per animation frame and skips empty toggleDetails', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'search';
    records = [
      { ...records[0], id: 'h-1', text: 'First hover row' },
      { ...records[0], id: 'h-2', text: 'Second hover row' },
      { ...records[0], id: 'h-3', text: 'Third hover row' },
    ];
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'h-1';
    const view = await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));

    // RC-07: multiple mouseMoves in the same frame emit only one clipboard_details_select for the final hovered row.
    const selectsBefore = calls('clipboard_details_select').length;
    fireEvent.mouseMove(row('h-2'), { clientX: 40, clientY: 90 });
    fireEvent.mouseMove(row('h-3'), { clientX: 40, clientY: 140 });
    expect(calls('clipboard_details_select')).toHaveLength(selectsBefore);
    await flushFrames();
    await waitFor(() => expect(calls('clipboard_details_select')).toHaveLength(selectsBefore + 1));
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'h-3' });
    view.unmount();

    // UX-32: Expand details does not invoke records_details_toggle when ordered.length === 0, while Collapse still works if already visible.
    records = [];
    bridge.snapshot.window.clipboardDetailVisible = false;
    bridge.snapshot.window.clipboardDetailId = null;
    await mount('clipboard');
    await waitFor(() => expect(screen.getByRole('status')).toBeTruthy());
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    expect(calls('records_details_toggle')).toHaveLength(0);

    await windowState({ clipboardDetailVisible: true });
    fireEvent.click(screen.getByRole('button', { name: 'Collapse preview' }));
    expect(calls('records_details_toggle')).toHaveLength(1);
  });

  it('uses Control aria-keyshortcuts when primaryModifier is control and renders distinct search timeout, load, and capture errors', async () => {
    bridge.snapshot.capabilities.primaryModifier = 'control';
    bridge.snapshot.clipboardControls.search = { mode: 'fuzzy', body: true, note: true, imageText: true };
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    // UX-17: RecordToolbar uses Control+ modifier prefix when primaryModifier === 'control'.
    const toolbarProps = {
      t: translator('en'),
      snapshot: { ...bridge.snapshot, capabilities: { ...bridge.snapshot.capabilities, primaryModifier: 'control' as const } },
      command: vi.fn(async () => {}),
      query: '',
      onQuery: vi.fn(),
      search: { current: null },
    };
    const toolbarRender = render(<RecordToolbar {...toolbarProps} />);
    expect(within(toolbarRender.container).getByRole('searchbox').getAttribute('aria-keyshortcuts')).toBe('Control+F');
    expect(within(toolbarRender.container).getByRole('button', { name: 'Pin window' }).getAttribute('aria-keyshortcuts')).toBe('Control+Alt+P');
    toolbarRender.unmount();

    // RB-20 & UX-19: clipboard_search_timeout maps to distinct timeout message with Retry; load and capture errors show distinct messages.
    const hook = renderHook(() => useClipboard(true, 'Saved', null));
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(1));
    queryHandler = async () => { throw new Error('clipboard_search_timeout'); };
    await act(async () => hook.result.current.refresh());
    expect(hook.result.current.searchError).toBe('timeout');
    expect(hook.result.current.queryError).toBe('timeout');
    hook.unmount();

    queryHandler = async ({ query }) => {
      if (query === 'slow') throw new Error('clipboard_search_timeout');
      if (query === 'fail') throw new Error('storage_unavailable');
      return page(query);
    };
    const searchInput = screen.getByRole('searchbox', { name: 'Search clipboard' });
    fireEvent.change(searchInput, { target: { value: 'slow' } });
    const timeoutAlert = await screen.findByRole('alert');
    expect(timeoutAlert.textContent).toContain('Search timed out. Try again or narrow your search.');
    expect(within(timeoutAlert).getByRole('button', { name: 'Retry' })).toBeTruthy();

    queryHandler = async () => page();
    fireEvent.click(within(timeoutAlert).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());

    queryHandler = async () => { throw new Error('storage_unavailable'); };
    fireEvent.change(searchInput, { target: { value: 'fail' } });
    const loadAlert = await screen.findByRole('alert');
    expect(loadAlert.textContent).toContain('Unable to load clipboard history. Try again.');

    queryHandler = async () => page();
    fireEvent.click(within(loadAlert).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());

    await emit('clipboard_capture_error', 'storage_unavailable');
    const captureAlert = await screen.findByRole('alert');
    expect(captureAlert.textContent).toContain('Could not save the latest clipboard record. Try again.');
    expect(document.querySelector('.record-feedback')).toBeNull();
  });

  it('copies records via menu and Command-C even without autoPaste without reordering or hiding', async () => {
    bridge.snapshot.capabilities.autoPaste = false;
    bridge.snapshot.capabilities.clipboardWrite = true;
    records = [
      { id: 'first', kind: 'text', text: 'First item', date: '2026-11-16T10:00:00Z', isFavorite: false, isPinned: false },
      { id: 'second', kind: 'text', text: 'Second item', date: '2026-11-16T09:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    const rowIds = () => [...listRows()].map((el) => (el as HTMLElement).dataset.recordId);
    await waitFor(() => expect(rowIds()).toEqual(['first', 'second']));

    // Context menu enables Copy even when Paste is disabled (!autoPaste), and Cmd+C (including macOS DOM copy event) triggers it while menu is open.
    fireEvent.contextMenu(row('second'));
    const menu = screen.getByRole('menu');
    expect(within(menu).getByRole('menuitem', { name: 'Paste' })).toHaveProperty('disabled', true);
    expect(within(menu).getByRole('menuitem', { name: 'Copy' })).toHaveProperty('disabled', false);
    const menuCopyEvent = new Event('copy', { bubbles: true, cancelable: true });
    expect(document.activeElement!.dispatchEvent(menuCopyEvent)).toBe(false);
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(1));
    expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'second' });
    expect(rowIds()).toEqual(['first', 'second']);
    expect(calls('window_hide')).toHaveLength(0);
    expect(calls('clipboard_record_use')).toHaveLength(0);

    // On macOS WKWebView, pressing Cmd+C dispatches a DOM copy event (not keydown).
    const firstBtn = row('first').querySelector('button')!;
    firstBtn.focus();
    const listCopyEvent = new Event('copy', { bubbles: true, cancelable: true });
    expect(firstBtn.dispatchEvent(listCopyEvent)).toBe(false);
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(2));
    expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });

    // Search input with active text selection yields DOM copy event to native copy.
    const search = screen.getByRole('searchbox') as HTMLInputElement;
    fireEvent.change(search, { target: { value: 'First' } });
    search.focus();
    search.setSelectionRange(0, 3);
    const selectedCopyEvent = new Event('copy', { bubbles: true, cancelable: true });
    expect(search.dispatchEvent(selectedCopyEvent)).toBe(true);
    expect(calls('clipboard_record_copy')).toHaveLength(2);
  });

  it('shows top feedback toast for copy, pin, bookmark, note save, delete, and failure states', async () => {
    bridge.snapshot.bookmarkGroups = [{ id: 'bm-1', name: 'Work', color: 'azure', position: 0, createdAt: 1 }];
    records = [
      { id: 'first', kind: 'text', text: 'First item', date: '2026-11-16T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'second', kind: 'text', text: 'Second item', date: '2026-11-16T09:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    let copyResult: { status: string; copyStatus: string; code: string | null } = { status: 'dispatched', copyStatus: 'current', code: null };
    let failUpdate = false;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_record_copy') return copyResult;
      if (name === 'clipboard_record_update' && failUpdate) throw new Error('storage_error');
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    const toast = () => document.querySelector('.clipboard-feedback-toast');

    // Copy success.
    fireEvent.keyDown(row('first').querySelector('button')!, { key: 'c', code: 'KeyC', metaKey: true });
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('copied');
      expect(toast()?.getAttribute('data-tone')).toBe('success');
      expect(toast()?.textContent).toBe('Copied');
    });

    // Pin & Unpin replace the single toast cleanly.
    fireEvent.contextMenu(row('first'));
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Pin' }));
    await waitFor(() => {
      expect(document.querySelectorAll('.clipboard-feedback-toast')).toHaveLength(1);
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('pinned');
      expect(toast()?.textContent).toBe('Pinned');
    });

    fireEvent.contextMenu(row('first'));
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Unpin' }));
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('unpinned');
      expect(toast()?.textContent).toBe('Unpinned');
    });

    // Tag & Remove tag (single group direct toggle).
    fireEvent.contextMenu(row('first'));
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Tag' }));
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('bookmarked');
      expect(toast()?.textContent).toBe('Tagged');
    });

    fireEvent.contextMenu(row('first'));
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Remove tag' }));
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('unbookmarked');
      expect(toast()?.textContent).toBe('Tag removed');
    });

    // Note save success.
    fireEvent.contextMenu(row('first'));
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Note' }));
    const titleInput = await screen.findByRole('textbox', { name: 'Title' });
    await waitFor(() => expect((titleInput as HTMLInputElement).disabled).toBe(false));
    fireEvent.change(titleInput, { target: { value: 'Quick note' } });
    fireEvent.click(screen.getByRole('button', { name: /Save/ }));
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('saved');
      expect(toast()?.textContent).toBe('Saved');
    });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    // Delete success.
    fireEvent.contextMenu(row('second'));
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Delete' }));
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('deleted');
      expect(toast()?.textContent).toBe('Deleted');
    });

    // Copy failure variants (file missing, image missing, cancelled stays silent).
    copyResult = { status: 'failed', copyStatus: 'not_written', code: 'clipboard_file_missing' };
    fireEvent.keyDown(row('first').querySelector('button')!, { key: 'c', code: 'KeyC', metaKey: true });
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('copyFileMissing');
      expect(toast()?.getAttribute('data-tone')).toBe('error');
      expect(toast()?.textContent).toBe('File not found');
    });

    copyResult = { status: 'failed', copyStatus: 'not_written', code: 'clipboard_image_missing' };
    fireEvent.keyDown(row('first').querySelector('button')!, { key: 'c', code: 'KeyC', metaKey: true });
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('copyImageMissing');
      expect(toast()?.textContent).toBe('Image not found');
    });

    // Cross-webview backend event displays toast and hides cleanly when the clipboard session resets.
    await emit('clipboard_feedback', 'pinned');
    await waitFor(() => expect(toast()?.getAttribute('data-feedback-kind')).toBe('pinned'));

    copyResult = { status: 'failed', copyStatus: 'not_written', code: 'cancelled' };
    fireEvent.keyDown(row('first').querySelector('button')!, { key: 'c', code: 'KeyC', metaKey: true });
    await waitFor(() => expect(toast()?.getAttribute('data-feedback-kind')).toBe('pinned'));

    // Update failure reports Action failed.
    failUpdate = true;
    fireEvent.contextMenu(row('first'));
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Pin' }));
    await waitFor(() => {
      expect(toast()?.getAttribute('data-feedback-kind')).toBe('actionFailed');
      expect(toast()?.getAttribute('data-tone')).toBe('error');
      expect(toast()?.textContent).toBe('Action failed');
    });

    // Hiding / resetting session clears any active toast immediately.
    await emit('window_state', { ...bridge.snapshot.window, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await waitFor(() => expect(toast()).toBeNull());
  });

  it('supports unified left click and middle click actions with zero delay', async () => {
    records = [
      { id: 'first', kind: 'text', text: 'First item', date: '2026-11-16T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'second', kind: 'text', text: 'Second item', date: '2026-11-16T09:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_record_copy') return { status: 'dispatched', copyStatus: 'current', code: null };
      return baseInvoke(name, args);
    });
    bridge.snapshot.clipboardControls.leftClickAction = 'clickCopy';
    bridge.snapshot.clipboardControls.middleClickAction = 'toggleDetail';
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    const firstButton = () => row('first').querySelector('button')!;
    const secondButton = () => row('second').querySelector('button')!;

    // Left click = clickCopy copies immediately without waiting; double-click does not trigger extra actions.
    fireEvent.click(firstButton(), { detail: 1 });
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(1));
    expect(calls('clipboard_record_copy')[0]?.[1]).toEqual({ recordId: 'first' });
    expect(calls('clipboard_record_use')).toHaveLength(0);
    await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copied'));
    fireEvent.doubleClick(firstButton(), { detail: 2 });
    expect(calls('clipboard_record_copy')).toHaveLength(1);
    expect(calls('clipboard_record_use')).toHaveLength(0);

    // Keyboard Enter still pastes independently of mouse configuration.
    fireEvent.keyDown(firstButton(), { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(1));
    expect(calls('clipboard_record_use')[0]?.[1]).toEqual({ recordId: 'first', action: 'activate' });

    // Middle click down+up on the same row toggles details immediately; moving off before mouseup cancels it.
    fireEvent.mouseDown(secondButton(), { button: 1 });
    fireEvent.mouseLeave(row('second'));
    fireEvent.mouseUp(secondButton(), { button: 1 });
    expect(calls('records_details_toggle')).toHaveLength(0);

    fireEvent.mouseDown(secondButton(), { button: 1 });
    fireEvent.mouseUp(secondButton(), { button: 1 });
    await waitFor(() => expect(calls('records_details_toggle')).toHaveLength(1));
    expect(calls('records_details_toggle')[0]?.[1]).toEqual({ recordId: 'second' });
    expect(bridge.snapshot.window.clipboardDetailVisible).toBe(true);

    // Left click = doubleClickPaste -> single click selects and updates open detail only; double-click pastes immediately.
    await emit('clipboard_controls_changed', {
      ...bridge.snapshot.clipboardControls,
      leftClickAction: 'doubleClickPaste',
      middleClickAction: 'copy',
    });
    fireEvent.click(firstButton(), { detail: 1 });
    expect(calls('clipboard_record_use')).toHaveLength(1);
    expect(bridge.snapshot.window.clipboardDetailId).toBe('first');

    fireEvent.doubleClick(secondButton(), { detail: 2 });
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(2));
    expect(calls('clipboard_record_use')[1]?.[1]).toEqual({ recordId: 'second', action: 'activate' });

    // Left click = doubleClickCopy -> double-click copies directly.
    await emit('clipboard_controls_changed', {
      ...bridge.snapshot.clipboardControls,
      leftClickAction: 'doubleClickCopy',
      middleClickAction: 'paste',
    });
    fireEvent.click(firstButton(), { detail: 1 });
    expect(calls('clipboard_record_copy')).toHaveLength(1);
    fireEvent.doubleClick(firstButton(), { detail: 2 });
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(2));
    expect(calls('clipboard_record_copy')[1]?.[1]).toEqual({ recordId: 'first' });

    // Middle click = paste pastes directly.
    fireEvent.mouseDown(secondButton(), { button: 1 });
    fireEvent.mouseUp(secondButton(), { button: 1 });
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(3));
    expect(calls('clipboard_record_use')[2]?.[1]).toEqual({ recordId: 'second', action: 'activate' });

    // Left click = toggleDetail -> single left click toggles preview detail without pasting/copying,
    // and mousedown-focus on a different row while detail is open does NOT prematurely call clipboard_details_select.
    const togglesBeforeLeftToggle = calls('records_details_toggle').length;
    await emit('clipboard_controls_changed', {
      ...bridge.snapshot.clipboardControls,
      leftClickAction: 'toggleDetail',
      middleClickAction: 'none',
    });
    await emit('window_changed', {
      ...bridge.snapshot.window,
      clipboardDetailVisible: true,
      clipboardDetailId: 'first',
      recordsBrowsing: true,
    });
    const selectsBeforeLeftToggle = calls('clipboard_details_select').length;
    fireEvent.mouseDown(secondButton(), { button: 0 });
    fireEvent.focus(secondButton());
    fireEvent.click(secondButton(), { detail: 1 });
    await waitFor(() => expect(calls('records_details_toggle')).toHaveLength(togglesBeforeLeftToggle + 1));
    expect(calls('clipboard_details_select')).toHaveLength(selectsBeforeLeftToggle);
    expect(calls('records_details_toggle').at(-1)?.[1]).toEqual({ recordId: 'second' });
    expect(calls('clipboard_record_use')).toHaveLength(3);
    expect(calls('clipboard_record_copy')).toHaveLength(2);

    // Left click = none -> neither single nor double click pastes or copies.
    await emit('clipboard_controls_changed', {
      ...bridge.snapshot.clipboardControls,
      leftClickAction: 'none',
      middleClickAction: 'none',
    });
    fireEvent.click(secondButton(), { detail: 1 });
    fireEvent.doubleClick(secondButton(), { detail: 2 });
    expect(calls('clipboard_record_use')).toHaveLength(3);
    expect(calls('clipboard_record_copy')).toHaveLength(2);
  });

  it('supports pure keyboard flow in ClipboardEditor unsaved-changes confirm on global navigation (focus Save, Tab trap, Cancel/Discard/Save on Enter)', async () => {
    const user = userEvent.setup();
    records = [{ ...records[0], id: 'kb-note', text: 'Original body' }];
    await mount('clipboard');
    await waitFor(() => expect(row('kb-note')).toBeTruthy());

    // Open Note editor, modify title, receive global navigation request -> Save changes? focuses Save ↵ directly.
    fireEvent.contextMenu(row('kb-note'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const editor = await screen.findByRole('dialog', { name: 'Note' });
    const titleInput = within(editor).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    fireEvent.change(titleInput, { target: { value: 'Draft title' } });
    await emit('records_navigation_requested', null);

    const confirm = await screen.findByRole('alertdialog', { name: 'Save Changes?' });
    expect(confirm.classList.contains('clipboard-delete-confirm')).toBe(true);
    expect(confirm.parentElement?.classList.contains('clipboard-delete-confirm-layer')).toBe(true);
    expect(editor.contains(confirm)).toBe(false);
    expect(editor.hasAttribute('inert')).toBe(true);
    // Left-click on backdrop cancels the navigation confirmation dialog and returns to the editor.
    fireEvent.pointerDown(confirm.parentElement!, { button: 0 });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(editor.hasAttribute('inert')).toBe(false);
    await emit('records_navigation_requested', null);
    const reopenedConfirm = await screen.findByRole('alertdialog', { name: 'Save Changes?' });
    const cancelBtn = within(reopenedConfirm).getByRole('button', { name: 'Cancel' });
    const discardBtn = within(reopenedConfirm).getByRole('button', { name: 'Discard' });
    const saveBtn = within(reopenedConfirm).getByRole('button', { name: 'Save' });
    expect(document.activeElement).toBe(saveBtn);
    expect(cancelBtn.querySelector('kbd')?.textContent).toBe('Esc');
    expect(saveBtn.querySelector('kbd')?.textContent).toBe('↵');

    // Tab wraps Save -> Cancel -> Discard -> Save; Shift+Tab wraps backwards.
    await user.tab();
    expect(document.activeElement).toBe(cancelBtn);
    await user.tab();
    expect(document.activeElement).toBe(discardBtn);
    await user.tab();
    expect(document.activeElement).toBe(saveBtn);
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(discardBtn);
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(cancelBtn);

    // Pressing Enter on Cancel returns to the editor preserving the draft.
    await user.keyboard('{Enter}');
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(document.activeElement).toBe(titleInput);
    expect(titleInput.value).toBe('Draft title');

    // Reopen navigation guard, move to Discard and press Enter -> closes without saving.
    await emit('records_navigation_requested', null);
    const confirmDiscard = await screen.findByRole('alertdialog', { name: 'Save Changes?' });
    within(confirmDiscard).getByRole('button', { name: 'Discard' }).focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update')).toHaveLength(0);

    // Reopen editor, modify title, trigger navigation guard, then immediate Enter saves without Tab.
    fireEvent.contextMenu(row('kb-note'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const editor2 = await screen.findByRole('dialog', { name: 'Note' });
    const titleInput2 = within(editor2).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    fireEvent.change(titleInput2, { target: { value: 'Saved by keyboard' } });
    await emit('records_navigation_requested', null);
    const confirmSave = await screen.findByRole('alertdialog', { name: 'Save Changes?' });
    expect(document.activeElement).toBe(within(confirmSave).getByRole('button', { name: 'Save' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({
      recordId: 'kb-note',
      action: 'edit',
      title: 'Saved by keyboard',
      text: 'Original body',
    });
  });

  it('promotes pasted records optimistically only when promoteOnPaste is enabled and never reorders on Cmd+C copy', async () => {
    records = [
      { id: 'pin-1', kind: 'text', text: 'Pinned record', date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true },
      { id: 'ord-1', kind: 'text', text: 'First ordinary', date: '2026-11-16T11:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'ord-2', kind: 'text', text: 'Second ordinary', date: '2026-11-16T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    const order = () => [...listRows()].map((el) => (el as HTMLElement).dataset.recordId);

    // 1) promoteOnPaste=false preserves order across activate, pastePlain, and Cmd+2 quick-paste.
    bridge.snapshot.clipboardControls.promoteOnPaste = false;
    await mount('clipboard');
    await waitFor(() => expect(order()).toEqual(['pin-1', 'ord-1', 'ord-2']));

    await act(async () => { fireEvent.click(row('ord-2').querySelector('.history-row-select')!); });
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'ord-2', action: 'activate' });
    expect(order()).toEqual(['pin-1', 'ord-1', 'ord-2']);

    fireEvent.keyDown(row('ord-2').querySelector('.history-row-select')!, { key: 'Enter', code: 'Enter', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'ord-2', action: 'pastePlain' }));
    expect(order()).toEqual(['pin-1', 'ord-1', 'ord-2']);

    fireEvent.keyDown(screen.getByRole('searchbox'), { key: '2', code: 'Digit2', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(3));
    expect(order()).toEqual(['pin-1', 'ord-1', 'ord-2']);

    // 2) promoteOnPaste=true promotes pasted ordinary item to top of unpinned items while Cmd+C never promotes.
    await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, promoteOnPaste: true });
    fireEvent.keyDown(row('ord-2').querySelector('.history-row-select')!, { key: 'c', code: 'KeyC', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(1));
    expect(order()).toEqual(['pin-1', 'ord-1', 'ord-2']);

    await act(async () => { fireEvent.click(row('ord-2').querySelector('.history-row-select')!); });
    await waitFor(() => expect(order()).toEqual(['pin-1', 'ord-2', 'ord-1']));
  });

  it('confirms deletion only for pinned records in Clipboard while keeping BookmarkDeleteDialog independent', async () => {
    records = [
      { id: 'regular', kind: 'text', text: 'Regular item', date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'pinned-item', kind: 'text', text: 'Pinned item', date: '2026-11-16T11:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true },
      { id: 'bookmarked-item', kind: 'text', text: 'Bookmarked item', date: '2026-11-16T10:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
    ];
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'bookmark_group_record_count') return 1;
      if (name === 'bookmark_group_delete') return undefined;
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(3));

    // Regular unmarked record deletes immediately without confirmation.
    clickRowMenu('regular', 'Delete');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(document.querySelector('[data-record-id="regular"]')).toBeNull());

    // Tagged-only (unpinned) record deletes immediately without confirmation.
    clickRowMenu('bookmarked-item', 'Delete');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(document.querySelector('[data-record-id="bookmarked-item"]')).toBeNull());

    // BookmarkDeleteDialog remains independent when deleting a bookmark group.
    fireEvent.click(filterTrigger());
    const editBm = document.querySelector<HTMLButtonElement>('[data-filter-option="bookmark:bm-1"]')!;
    fireEvent.keyDown(editBm, { key: 'Backspace', code: 'Backspace' });
    const groupDeleteDialog = await screen.findByRole('alertdialog', { name: 'Delete Tag?' });
    expect(groupDeleteDialog.textContent).toContain('Tag "Tag 1"');
    fireEvent.click(within(groupDeleteDialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());

    // Pinned record requires confirmation before deletion.
    clickRowMenu('pinned-item', 'Delete');
    const pinnedDialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    expect(pinnedDialog.textContent).toContain('This record is pinned and cannot be recovered once deleted.');
    fireEvent.click(within(pinnedDialog).getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(document.querySelector('[data-record-id="pinned-item"]')).toBeNull());
  });

  it('supports independent keepSearchOnHide and keepFilterOnHide toggles while always clearing transient overlays', async () => {
    records = [
      { id: 'img-alpha', kind: 'image', text: 'Alpha image', date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'txt-alpha', kind: 'text', text: 'Alpha text', date: '2026-11-16T11:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    // 1) keepSearchOnHide=true, keepFilterOnHide=false -> retains query, resets filter to 'all'.
    await emit('clipboard_controls_changed', {
      ...bridge.snapshot.clipboardControls,
      keepSearchOnHide: true,
      keepFilterOnHide: false,
    });
    selectFooterFilter('image');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'Alpha' } });
    await waitFor(() => expect(calls('clipboard_query').at(-1)?.[1]).toEqual({ query: 'Alpha', favoritesOnly: false, kind: 'image', cursor: null }));
    await waitFor(() => expect(document.querySelector('.clipboard-panel')?.hasAttribute('data-focus-ready')).toBe(true));

    // Open transient overlays (HotKey + commandHeld) before hiding.
    fireEvent.keyDown(window, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(row('img-alpha').querySelector('.clipboard-quick-paste-hint')?.textContent).toBe('1');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();

    await windowState({ clipboardVisible: false, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await windowState({ clipboardVisible: true, recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('Alpha');
    expect(filterTrigger().dataset.filter).toBe('all');
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
    expect(row('img-alpha').querySelector('.clipboard-quick-paste-hint')).toBeNull();
    await waitFor(() => expect(listRows()).toHaveLength(2));

    // 2) keepSearchOnHide=true, keepFilterOnHide=true -> retains both query and active filter across hide/show.
    await emit('clipboard_controls_changed', {
      ...bridge.snapshot.clipboardControls,
      keepSearchOnHide: true,
      keepFilterOnHide: true,
    });
    selectFooterFilter('image');
    await waitFor(() => expect(listRows()).toHaveLength(1));
    await windowState({ clipboardVisible: false, recordsSession: (bridge.snapshot.window.recordsSession ?? 0) + 1 });
    await windowState({ clipboardVisible: true, recordsFocus: (bridge.snapshot.window.recordsFocus ?? 0) + 1 });
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('Alpha');
    expect(filterTrigger().dataset.filter).toBe('image');
    await waitFor(() => expect(listRows()).toHaveLength(1));
  });

  it('shows quick-paste badges 1..9 sequentially from pinned items across top 9 rows, keeps visual order on reorder, and ignores ⌘0/⌘B', async () => {
    bridge.snapshot.clipboardControls.promoteOnPaste = false;
    records = [
      { id: 'pin-a', kind: 'text', text: 'Pinned A', date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true },
      { id: 'pin-b', kind: 'text', text: 'Pinned B', date: '2026-11-16T11:30:00Z', isFavorite: false, bookmarkId: null, isPinned: true },
      ...Array.from({ length: 10 }, (_, i) => ({
        id: `ord-${i + 1}`,
        kind: 'text' as const,
        text: `Ordinary ${i + 1}`,
        date: `2026-11-16T10:${String(20 - i).padStart(2, '0')}:00Z`,
        isFavorite: false,
        bookmarkId: null,
        isPinned: false,
      })),
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(12));
    const search = screen.getByRole('searchbox');
    const hint = (id: string) => row(id).querySelector('.clipboard-quick-paste-hint')?.textContent;

    // Holding Meta shows 1..9 starting at pin-a (1), pin-b (2), ord-1 (3) ... ord-7 (9), none on ord-8..ord-10.
    fireEvent.keyDown(search, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(hint('pin-a')).toBe('1');
    expect(hint('pin-b')).toBe('2');
    expect(hint('ord-1')).toBe('3');
    expect(hint('ord-7')).toBe('9');
    expect(hint('ord-8')).toBeUndefined();
    expect(hint('ord-10')).toBeUndefined();

    // Cmd+1 pastes pin-a, Cmd+9 pastes ord-7, Cmd+0 and Cmd+B do not trigger quick paste.
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pin-a', action: 'paste' }));
    fireEvent.keyDown(search, { key: '9', code: 'Digit9', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'ord-7', action: 'paste' }));
    const usesAfter9 = calls('clipboard_record_use').length;
    fireEvent.keyDown(search, { key: '0', code: 'Digit0', metaKey: true });
    fireEvent.keyDown(search, { key: 'b', code: 'KeyB', metaKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(usesAfter9);

    // Reordering pinned items swaps rows in records, while visual slots stay 1 then 2 from top to bottom.
    [records[0], records[1]] = [records[1], records[0]];
    await emit('clipboard_changed', { revision: 99, immediate: true });
    await waitFor(() => expect(hint('pin-b')).toBe('1'));
    expect(hint('pin-a')).toBe('2');
    fireEvent.keyDown(search, { key: '1', code: 'Digit1', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pin-b', action: 'paste' }));
    const usesAfterReorder = calls('clipboard_record_use').length;

    // User-bound Cmd+2 for favorite takes precedence over quick-paste slot 2 and omits slot 2 badge.
    await emit('clipboard_controls_changed', {
      ...bridge.snapshot.clipboardControls,
      shortcuts: {
        ...bridge.snapshot.clipboardControls.shortcuts,
        favorite: { enabled: true, binding: { code: 'Digit2', modifiers: ['meta'] } },
      },
    });
    expect(hint('pin-b')).toBe('1');
    expect(hint('pin-a')).toBeUndefined();
    expect(hint('ord-7')).toBe('9');
    const updatesBefore2 = calls('clipboard_record_update').length;
    fireEvent.keyDown(search, { key: '2', code: 'Digit2', metaKey: true });
    await waitFor(() => expect(calls('clipboard_record_update')).toHaveLength(updatesBefore2 + 1));
    expect(calls('clipboard_record_use')).toHaveLength(usesAfterReorder);
  });

  it('deletes unmarked text records directly when ClipboardEditor content is cleared, and confirms pinned records', async () => {
    const user = userEvent.setup();
    records = [
      { id: 'pin-empty', kind: 'text', title: 'Pinned note', text: 'Pinned body', date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true },
      { id: 'plain-empty', kind: 'text', title: 'Keep title', text: 'Plain body', date: '2026-11-16T11:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'neighbor-row', kind: 'text', text: 'Neighbor body', date: '2026-11-16T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'img-note', kind: 'image', title: 'Shot note', text: 'Image 100 x 100', date: '2026-11-16T09:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(4));

    // 1) Unmarked text record: whitespace-only content with non-empty title switches Save -> red Delete and deletes directly on Enter.
    fireEvent.contextMenu(row('plain-empty'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const editor = await screen.findByRole('dialog', { name: 'Note' });
    expect(editor.querySelector('.clipboard-editor-title')?.textContent).toBe('Note');
    const contentBox = within(editor).getByRole<HTMLTextAreaElement>('textbox', { name: 'Content' });
    const saveBtn = within(editor).getByRole('button', { name: 'Save' });
    expect(saveBtn.className).not.toContain('clipboard-dialog-primary');
    expect(saveBtn.className).not.toContain('clipboard-editor-danger-action');

    fireEvent.change(contentBox, { target: { value: '  \n\t  ' } });
    const deleteBtn = within(editor).getByRole('button', { name: 'Delete' });
    expect(deleteBtn.className).toContain('clipboard-editor-danger-action');
    fireEvent.keyDown(contentBox, { key: 'Enter', code: 'Enter' });

    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'plain-empty', action: 'delete' });
    await waitFor(() => expect(screen.queryByText('Plain body')).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(row('neighbor-row').querySelector('.history-row-select')));

    // 2) Pinned text record: clearing content + Enter opens inline Delete confirmation without Discard; Cancel returns to Content; Confirm deletes.
    fireEvent.contextMenu(row('pin-empty'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const pinnedEditor = await screen.findByRole('dialog', { name: 'Note' });
    const pinnedContent = within(pinnedEditor).getByRole<HTMLTextAreaElement>('textbox', { name: 'Content' });
    fireEvent.change(pinnedContent, { target: { value: '' } });
    fireEvent.keyDown(pinnedContent, { key: 'Enter', code: 'Enter' });

    const confirmDelete = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    expect(confirmDelete.classList.contains('clipboard-delete-confirm')).toBe(true);
    expect(confirmDelete.parentElement?.classList.contains('clipboard-delete-confirm-layer')).toBe(true);
    expect(pinnedEditor.contains(confirmDelete)).toBe(false);
    expect(pinnedEditor.hasAttribute('inert')).toBe(true);
    expect(confirmDelete.textContent).toContain('This record is pinned and cannot be recovered once deleted.');
    expect(within(confirmDelete).queryByRole('button', { name: 'Discard' })).toBeNull();
    const confirmDeleteBtn = within(confirmDelete).getByRole('button', { name: 'Delete' });
    expect(document.activeElement).toBe(confirmDeleteBtn);
    expect(confirmDeleteBtn.className).toContain('clipboard-editor-danger-action');

    fireEvent.click(within(confirmDelete).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(document.activeElement).toBe(pinnedContent);
    expect(pinnedContent.value).toBe('');

    // 3) Escape while emptied on pinned record closes directly without deleting or opening alertdialog.
    fireEvent.keyDown(pinnedContent, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(row('pin-empty')).toBeTruthy();

    // 4) Reopen pinned record, clear content, press Enter -> shows Delete prompt, immediate Enter confirms delete.
    fireEvent.contextMenu(row('pin-empty'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const pinnedEditor2 = await screen.findByRole('dialog', { name: 'Note' });
    const pinnedContent2 = within(pinnedEditor2).getByRole<HTMLTextAreaElement>('textbox', { name: 'Content' });
    fireEvent.change(pinnedContent2, { target: { value: '' } });
    fireEvent.keyDown(pinnedContent2, { key: 'Enter', code: 'Enter' });
    await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    await user.keyboard('{Enter}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'pin-empty', action: 'delete' });

    // 5) Image record: clearing title keeps Save button and never switches to Delete.
    fireEvent.contextMenu(row('img-note'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const imgEditor = await screen.findByRole('dialog', { name: 'Note' });
    const imgTitle = within(imgEditor).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    fireEvent.change(imgTitle, { target: { value: '' } });
    const imgSave = within(imgEditor).getByRole('button', { name: 'Save' });
    expect(imgSave.className).not.toContain('clipboard-editor-danger-action');
    fireEvent.click(imgSave);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'img-note', action: 'edit', title: '' });
  });

  it('prunes oversized inactive filter buckets while keeping active and shallow buckets warm', () => {
    const makePage = (prefix: string, count: number): ClipboardPage => ({
      records: Array.from({ length: count }, (_, i) => ({
        id: `${prefix}-${i}`,
        kind: 'text',
        text: `entry ${i}`,
        date: '2026-11-16T12:00:00Z',
        isFavorite: false,
        bookmarkId: null,
        isPinned: false,
      })),
      cursor: null,
      hasMore: count >= 50,
      totalRecords: count,
    });
    const pages = new Map<string, ClipboardPage>([
      ['all:', makePage('all', 1000)],
      ['image:', makePage('img', 1000)],
      ['files:', makePage('file', 1000)],
      ['text:', makePage('txt', INACTIVE_BUCKET_MAX_RECORDS)],
    ]);
    const invalidPages = new Map<string, number>([
      ['image:', 1000],
      ['files:', 1000],
      ['text:', INACTIVE_BUCKET_MAX_RECORDS],
    ]);

    pruneInactiveFilterBuckets(pages, invalidPages, 'all:');

    // Active deep bucket (1000) and shallow inactive bucket (<=100) stay cached; deep inactive buckets are evicted.
    expect([...pages.keys()]).toEqual(['all:', 'text:']);
    expect(pages.get('all:')?.records).toHaveLength(1000);
    expect(pages.get('text:')?.records).toHaveLength(INACTIVE_BUCKET_MAX_RECORDS);
    expect(invalidPages.has('image:')).toBe(false);
    expect(invalidPages.has('files:')).toBe(false);
    expect(invalidPages.has('text:')).toBe(true);
  });
  it('keeps old/newer cursor seek working and jumps via ordinaryOffset when dragging scrollbar into unloaded history', async () => {
    const pinCount = 2;
    const count = 400;
    const data = Array.from({ length: pinCount + count }, (_, i) => ({
      ...records[0],
      id: `jump-${i}`,
      text: `Jump record ${i}`,
      isPinned: i < pinCount,
    }));
    const boundary = (i: number) => ({ pinned: i < pinCount, createdAt: 123, sequence: i + 701, favoriteOrder: 1701 - i });
    queryHandler = async ({ cursor, direction, ordinaryOffset }) => {
      if (typeof ordinaryOffset === 'number' && ordinaryOffset > 0) {
        const clampedOffset = Math.min(ordinaryOffset, Math.max(0, count - 50));
        const start = pinCount + clampedOffset;
        const end = Math.min(data.length, start + 50);
        const rows = data.slice(start, end);
        const hasMore = end < data.length;
        return {
          records: rows,
          totalRecords: data.length,
          hasMore,
          ordinaryOffset: clampedOffset,
          cursor: hasMore ? boundary(end - 1) : null,
          firstOrdinaryCursor: rows.length ? boundary(start) : null,
          lastOrdinaryCursor: rows.length ? boundary(end - 1) : null,
        };
      }
      const edge = cursor ? (cursor as ReturnType<typeof boundary>).sequence - 701 : -1;
      const newer = direction === 'newer';
      const start = newer ? Math.max(pinCount, edge - 50) : edge + 1;
      const end = newer ? edge : Math.min(data.length, start + 50);
      const rows = data.slice(start, end);
      const hasMore = newer ? start > pinCount : end < data.length;
      const first = Math.max(pinCount, start);
      return {
        records: rows,
        totalRecords: data.length,
        hasMore,
        cursor: hasMore ? boundary(newer ? start : end - 1) : null,
        firstOrdinaryCursor: first < end ? boundary(first) : null,
        lastOrdinaryCursor: first < end ? boundary(end - 1) : null,
      };
    };

    const view = await mount('clipboard');
    await waitFor(() => expect(document.querySelector('.history-items')?.getAttribute('data-loaded-count')).toBe('48'));
    const viewport = document.querySelector<HTMLElement>('.history-viewport')!;
    const pinnedEl = document.querySelector<HTMLElement>('.history-pinned')!;
    const scroller = document.querySelector<HTMLElement>('.history-list')!;
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, value: 400 });
    Object.defineProperty(pinnedEl, 'offsetHeight', { configurable: true, value: 76 });
    Object.defineProperties(scroller, {
      clientHeight: { configurable: true, value: 324 },
      scrollHeight: { configurable: true, value: 48 * 34 },
    });
    fireEvent.scroll(scroller);

    // Scrollbar starts below pinned rows and reflects global range (~400 rows, not 48).
    const scrollbar = screen.getByRole('scrollbar');
    expect(scrollbar.style.top).toBe('76px');
    const thumb = scrollbar.firstElementChild as HTMLElement;
    const thumbYMatch = () => {
      const m = /translateY\(([-0-9.]+)px\)/.exec(thumb.style.transform);
      return m ? Number(m[1]) : 0;
    };

    // Scrolling near bottom of page 1 must not saturate the thumb at 100%, and loading page 2 must not bounce upward.
    scroller.scrollTop = 48 * 34 - 324;
    fireEvent.scroll(scroller);
    const maxTravel = 324 - parseFloat(thumb.style.height);
    const yAfterPage1 = thumbYMatch();
    expect(yAfterPage1).toBeLessThan(maxTravel * 0.4);
    await waitFor(() => expect(document.querySelector('.history-items')?.getAttribute('data-loaded-count')).toBe('98'));
    Object.defineProperties(scroller, {
      clientHeight: { configurable: true, value: 324 },
      scrollHeight: { configurable: true, value: 98 * 34 },
    });
    fireEvent.scroll(scroller);
    expect(Math.abs(thumbYMatch() - yAfterPage1)).toBeLessThan(3);

    // Clicking deep on the scrollbar track issues ordinaryOffset query and stays bounded (<= 250).
    Object.defineProperty(scrollbar, 'getBoundingClientRect', {
      configurable: true,
      value: () => ({ left: 0, right: 12, top: 76, bottom: 400, width: 12, height: 324 }),
    });
    fireEvent.pointerDown(scrollbar, { pointerId: 4, button: 0, clientY: 340 });
    fireEvent.lostPointerCapture(scrollbar, { pointerId: 4 });
    await waitFor(() => expect(calls('clipboard_query').some(([, args]) => typeof (args as { ordinaryOffset?: number }).ordinaryOffset === 'number')).toBe(true));
    const loadedCount = Number(document.querySelector('.history-items')?.getAttribute('data-loaded-count'));
    expect(loadedCount).toBeLessThanOrEqual(250);
    expect(document.querySelectorAll('.history-pinned .history-row')).toHaveLength(pinCount);
    view.unmount();
  });

  it('skips DOM row anchor scans in useRecordBrowser when trackDomAnchor returns false', () => {
    const element = document.createElement('div');
    const querySpy = vi.spyOn(element, 'querySelectorAll');
    const list = { current: element };
    element.scrollTop = 180;
    const hook = renderHook(
      ({ track }) => useRecordBrowser(1, true, list, () => true, () => true, null, undefined, false, () => track),
      { initialProps: { track: false } },
    );
    act(() => hook.result.current.remember());
    expect(querySpy).not.toHaveBeenCalled();
    hook.rerender({ track: true });
    act(() => hook.result.current.remember());
    expect(querySpy).toHaveBeenCalled();
  });
});

describe('ordinary keyset window', () => {
  // Equal display dates: only opaque server cursors (including favoriteOrder) can seek.
  function fixture(pinCount = 3, count = 1200) {
    const data = Array.from({ length: pinCount + count }, (_, i) => ({ ...records[0], id: `key-${i}`, isPinned: i < pinCount }));
    const boundary = (i: number) => ({ pinned: i < pinCount, createdAt: 123, sequence: i + 701, favoriteOrder: 1701 - i });
    const query: NonNullable<typeof queryHandler> = async ({ kind, cursor, direction }) => {
      if (kind && kind !== 'text') return { ...page(), records: [], totalRecords: 0 };
      const edge = cursor ? (cursor as ReturnType<typeof boundary>).sequence - 701 : -1;
      if (cursor) expect(cursor).toEqual(boundary(edge));
      const newer = direction === 'newer';
      const start = newer ? Math.max(pinCount, edge - 50) : edge + 1;
      const end = newer ? edge : Math.min(data.length, start + 50);
      const rows = data.slice(start, end);
      const hasMore = newer ? start > pinCount : end < data.length;
      const first = Math.max(pinCount, start);
      return { records: rows, totalRecords: data.length, hasMore,
        cursor: hasMore ? boundary(newer ? start : end - 1) : null,
        firstOrdinaryCursor: first < end ? boundary(first) : null, lastOrdinaryCursor: first < end ? boundary(end - 1) : null };
    };
    queryHandler = query;
    return { data, query, pinCount };
  }

  it('seeks in both directions, retains every pin, and refreshes from the resident edge without replaying missing pages', async () => {
    const { data, pinCount } = fixture(62);
    const hook = renderHook(({ kind }) => useClipboard(true, '', null, () => true, kind), { initialProps: { kind: null as ClipboardKind | null } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(50));
    const ordinary = () => hook.result.current.page.records.filter(row => !row.isPinned).map(row => row.id);
    for (let n = 0; n < 20; n++) {
      await act(async () => hook.result.current.loadMore());
      expect(ordinary().length).toBeLessThanOrEqual(250);
    }
    const deep = ordinary();
    expect(deep).toEqual(data.slice(800, 1050).map(row => row.id));
    expect(hook.result.current.page.records.filter(row => row.isPinned)).toEqual(data.slice(0, pinCount).map(row => ({ ...row, sourceApp: null })));
    expect(hook.result.current.page.homeSlotIds).toEqual(data.slice(pinCount, pinCount + 9).map(row => row.id));
    const before = calls('clipboard_query').length;
    await act(async () => Promise.all([hook.result.current.loadMore('newer'), hook.result.current.loadMore('newer')]).then(() => {}));
    expect(calls('clipboard_query')).toHaveLength(before + 1);
    expect(ordinary()).toEqual(data.slice(750, 1000).map(row => row.id));
    await act(async () => hook.result.current.loadMore());
    expect(ordinary()).toEqual(deep);
    hook.rerender({ kind: 'image' });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(0));
    hook.rerender({ kind: null });
    expect(ordinary()).toEqual(deep);
    const reload = calls('clipboard_query').length;
    await emit('clipboard_changed', { immediate: true });
    await waitFor(() => expect(hook.result.current.loading).toBe(false));
    expect(ordinary()).toEqual(deep);
    const reads = calls('clipboard_query').slice(reload).map(([, args]) => args as { cursor: { sequence: number } | null });
    expect(reads[0].cursor!.sequence).toBe(701 + 799);
    expect(reads.length).toBeLessThanOrEqual(7); // five resident pages and two head pages for pins/slots
    expect(reads.every(({ cursor }) => !cursor || cursor.sequence <= 701 + 49 || cursor.sequence >= 701 + 799)).toBe(true);
    for (let i = 0; i < 20 && hook.result.current.page.hasNewer; i++) await act(async () => hook.result.current.loadMore('newer'));
    expect(ordinary()[0]).toBe(data[pinCount].id);
    expect(hook.result.current.page.hasNewer).toBe(false);
    expect(hook.result.current.page.hasMore).toBe(true);
  });

  it('restores an evicted category by boundary and keeps changed home slots separate from deep rows', async () => {
    const { data } = fixture(0);
    const hook = renderHook(({ kind }) => useClipboard(true, '', null, () => true, kind), { initialProps: { kind: null as ClipboardKind | null } });
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(50));
    for (let i = 0; i < 12; i++) await act(async () => hook.result.current.loadMore());
    const old = hook.result.current.page.records.map(row => row.id);
    for (const kind of ['image', 'link', 'color', 'files'] as const) {
      hook.rerender({ kind });
      await waitFor(() => expect(hook.result.current.displayReady).toBe(true));
    }
    data[0] = { ...data[0], id: 'new-home-id' };
    const before = calls('clipboard_query').length;
    hook.rerender({ kind: null });
    await waitFor(() => expect(hook.result.current.displayReady).toBe(true));
    expect(calls('clipboard_query').length - before).toBe(6);
    expect(calls('clipboard_query')[before][1]).toMatchObject({ cursor: { sequence: 701 + 399 } });
    expect(hook.result.current.page.records.map(row => row.id)).toEqual(old);
    expect(hook.result.current.page.homeSlotIds?.[0]).toBe('new-home-id');
  });

  it('keeps older-only hosts navigable beyond the reversible budget without inventing reverse cursors', async () => {
    const { query } = fixture(0);
    queryHandler = async args => {
      const { firstOrdinaryCursor: _first, lastOrdinaryCursor: _last, ...legacy } = await query(args);
      return legacy;
    };
    const hook = renderHook(() => useClipboard(true, '', null));
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(50));
    for (let i = 0; i < 6; i++) await act(async () => hook.result.current.loadMore());
    expect(hook.result.current.page.records).toHaveLength(350);
    expect(hook.result.current.page.records[0].id).toBe('key-0');
    const reads = calls('clipboard_query').length;
    await act(async () => hook.result.current.loadMore('newer'));
    expect(calls('clipboard_query')).toHaveLength(reads);
  });

  it('compensates scroll by ID and pixel offset, restores a category, and keeps digit slots on its home page', async () => {
    fixture(2);
    await mount('clipboard');
    const items = document.querySelector<HTMLElement>('.history-items')!;
    const list = document.querySelector<HTMLElement>('.history-list')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('48'));
    Object.defineProperties(list, {
      clientHeight: { configurable: true, value: 100 },
      scrollHeight: { configurable: true, get: () => Number(items.dataset.loadedCount) * 34 },
    });
    async function older() {
      list.scrollTop = list.scrollHeight - 117;
      const before = calls('clipboard_query').length;
      await act(async () => { fireEvent.scroll(list); });
      expect(calls('clipboard_query')).toHaveLength(before + 1);
    }
    for (let i = 0; i < 4; i++) await older();
    expect(items.dataset.loadedCount).toBe('248');
    await older();
    // First partial ordinary page (48 rows) was evicted, not the pinned prefix.
    const anchoredTop = 248 * 34 - 117 - 48 * 34;
    expect(list.scrollTop).toBe(anchoredTop);
    expect(row('key-246')).not.toBeNull();
    expect(row('key-0')).not.toBeNull();
    selectFooterFilter('image');
    await waitFor(() => expect(items.dataset.loadedCount).toBe('0'));
    selectFooterFilter('all');
    await waitFor(() => expect(items.dataset.loadedCount).toBe('250'));
    expect(list.scrollTop).toBe(anchoredTop);
    fireEvent.keyDown(screen.getByRole('searchbox'), { key: '1', code: 'Digit1', metaKey: true });
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'key-0', action: 'paste' });
    fireEvent.keyDown(screen.getByRole('searchbox'), { key: '3', code: 'Digit3', metaKey: true });
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'key-2', action: 'paste' });
  });

  it('does not retarget implicit shortcuts when the locked detail leaves the ordinary window', async () => {
    fixture(0, 300);
    await mount('clipboard');
    const items = document.querySelector<HTMLElement>('.history-items')!;
    const list = document.querySelector<HTMLElement>('.history-list')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('50'));
    await windowState({ clipboardDetailVisible: true, clipboardDetailId: 'key-0', recordsBrowsing: false });
    Object.defineProperties(list, {
      clientHeight: { configurable: true, value: 100 },
      scrollHeight: { configurable: true, get: () => Number(items.dataset.loadedCount) * 34 },
    });
    for (let i = 0; i < 5; i++) {
      list.scrollTop = list.scrollHeight - 100;
      await act(async () => { fireEvent.scroll(list); });
    }
    expect(items.dataset.loadedCount).toBe('250');
    expect(bridge.snapshot.window.clipboardDetailId).toBe('key-0');
    const search = screen.getByRole('searchbox');
    act(() => search.focus());
    fireEvent.copy(search);
    fireEvent.keyDown(search, { key: 'c', code: 'KeyC', metaKey: true });
    await act(async () => { fireEvent.keyDown(search, { key: 'Backspace', code: 'Backspace', metaKey: true }); });
    expect([...calls('clipboard_record_copy'), ...calls('clipboard_record_update')]).toEqual([]);

    fireEvent.copy(row('key-249'));
    expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'key-249' });
  });

  it('uses the scroll-time geometry when the requested viewport is not mounted yet and measured layout changes before the reply', async () => {
    const { query } = fixture(0);
    await mount('clipboard');
    const items = document.querySelector<HTMLElement>('.history-items')!;
    const list = document.querySelector<HTMLElement>('.history-list')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('50'));
    Object.defineProperties(list, {
      clientHeight: { configurable: true, value: 100 },
      scrollHeight: { configurable: true, get: () => Number(items.dataset.loadedCount) * 34 + 12 },
    });
    let padding = 4;
    const rect = (top: number, height: number) => new DOMRect(0, top, 300, height);
    const real = HTMLElement.prototype.getBoundingClientRect;
    const geometry = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      if (this === list) return rect(100, 100);
      const origin = 100 + padding - list.scrollTop;
      if (this === items) return rect(origin, list.scrollHeight - 12);
      if (this.parentElement === items && this.dataset.recordId) return rect(origin + Number(this.dataset.recordId.slice(4)) * 34, 32);
      return real.call(this);
    });
    try {
      let finish!: () => void;
      queryHandler = async args => { await new Promise<void>(resolve => { finish = resolve; }); return query(args); };
      const top = 46 * 34 + 7;
      list.scrollTop = top;
      expect(row('key-46')).toBeNull();
      fireEvent.scroll(list);
      padding += 6;
      await act(async () => finish());
      expect(items.dataset.loadedCount).toBe('100');
      expect(list.scrollTop).toBe(top + 6);
      expect(row('key-46').getBoundingClientRect().top - list.getBoundingClientRect().top).toBe(-3);
    } finally { geometry.mockRestore(); }
  });

  it('reanchors an invalidated page to the nearest surviving neighbor when the visible row and its immediate neighbors disappear', async () => {
    const { data } = fixture(0);
    await mount('clipboard');
    const items = document.querySelector<HTMLElement>('.history-items')!;
    const list = document.querySelector<HTMLElement>('.history-list')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('50'));
    Object.defineProperties(list, {
      clientHeight: { configurable: true, value: 100 },
      scrollHeight: { configurable: true, value: 50 * 34 },
    });
    list.scrollTop = 11 * 34 + 7;
    fireEvent.scroll(list);
    data.splice(9, 5); // key-8 and key-14 tie; prefer the following row
    data.splice(1, 1);
    await emit('clipboard_changed', { immediate: true });
    await waitFor(() => expect(row('key-11')).toBeNull());
    expect(data[8].id).toBe('key-14');
    expect(list.scrollTop).toBe(8 * 34 + 7);
  });

  it('continues ArrowDown and ArrowUp across pending page edges without jumping to the pins', async () => {
    const { query } = fixture(2);
    await mount('clipboard');
    const items = document.querySelector<HTMLElement>('.history-items')!;
    const list = document.querySelector<HTMLElement>('.history-list')!;
    await waitFor(() => expect(items.dataset.loadedCount).toBe('48'));
    Object.defineProperties(list, {
      clientHeight: { configurable: true, value: 100 },
      scrollHeight: { configurable: true, get: () => Number(items.dataset.loadedCount) * 34 },
    });
    for (let i = 0; i < 4; i++) {
      list.scrollTop = list.scrollHeight - 100;
      await act(async () => { fireEvent.scroll(list); });
    }
    let finish!: () => void;
    queryHandler = async args => { await new Promise<void>(resolve => { finish = resolve; }); return query(args); };
    async function cross(top: number, from: string, key: string, to: string) {
      list.scrollTop = top;
      fireEvent.scroll(list); // starts the edge request before the key arrives
      const button = row(from).querySelector<HTMLButtonElement>('button')!;
      act(() => button.focus());
      const reads = calls('clipboard_query').length;
      fireEvent.keyDown(button, { key });
      expect(calls('clipboard_query')).toHaveLength(reads);
      await act(async () => finish());
      expect(document.activeElement?.closest<HTMLElement>('.history-row')?.dataset.recordId).toBe(to);
    }
    await cross(list.scrollHeight - 100, 'key-249', 'ArrowDown', 'key-250');
    await cross(3, 'key-50', 'ArrowUp', 'key-49');
  });

  it('does not evict under a drag started while an older page was in flight', async () => {
    const { query } = fixture(0);
    let frozen = false;
    const hook = renderHook(() => useClipboard(true, '', null, undefined, null, '', true, { frozen: () => frozen, scrollTop: () => 0, capture: () => null }));
    await waitFor(() => expect(hook.result.current.page.records).toHaveLength(50));
    for (let i = 0; i < 4; i++) await act(async () => hook.result.current.loadMore());
    const resident = hook.result.current.page;
    let finish!: () => void;
    queryHandler = async args => { await new Promise<void>(resolve => { finish = resolve; }); return query(args); };
    act(() => { void hook.result.current.loadMore(); });
    frozen = true;
    await act(async () => finish());
    expect(hook.result.current.page).toBe(resident);
    frozen = false;
    queryHandler = query;
    await act(async () => hook.result.current.loadMore());
    expect(hook.result.current.page.records[0].id).toBe('key-50');
  });
});

describe('list thumbnail admission', () => {
  it('starts one element for duplicate URLs, promotes a surviving subscriber and does not block detail', async () => {
    const previews = (leader: boolean) => <>
      {leader && <ImagePreview key="leader" recordId="shared-thumb" native />}
      <ImagePreview key="same" recordId="shared-thumb" native />
      <ImagePreview key="revision" recordId="shared-thumb" cacheBust={2} native />
      <ImagePreview key="detail" recordId="shared-thumb" native detailScope />
      <ImagePreview key="third" recordId="third-thumb" native />
    </>;
    const view = render(previews(true));
    const images = () => Array.from(view.container.querySelectorAll('img'));
    const [leader, follower, revision, detail, third] = images();
    const url = leader.getAttribute('src');
    expect(url).toContain('/image/shared-thumb?');
    expect(follower.hasAttribute('src')).toBe(false);
    expect(revision.src).toContain('&v=2');
    expect(detail.src).toContain('&scope=detail');
    expect(third.hasAttribute('src')).toBe(false);
    view.rerender(previews(false));
    await waitFor(() => expect(follower.getAttribute('src')).toBe(url));
    view.rerender(previews(true));
    const newFollower = images()[0];
    expect(newFollower.hasAttribute('src')).toBe(false);
    fireEvent.load(follower);
    expect(newFollower.getAttribute('src')).toBe(url);
    await waitFor(() => expect(third.src).toContain('/image/third-thumb?'));
  });

  it('cancels the last waiting subscriber on exit and admits a single-file cover again on rapid return', async () => {
    let observe!: IntersectionObserverCallback;
    const previous = globalThis.IntersectionObserver;
    vi.stubGlobal('IntersectionObserver', class {
      constructor(cb: IntersectionObserverCallback) { observe = cb; }
      observe() {} unobserve() {} disconnect() {}
    });
    try {
      const file = { path: '/a.png', name: 'a.png', exists: true, isDir: false, isImage: true, iconDataUrl: null, mtimeMs: 123 };
      const view = render(<>
        <ImagePreview recordId="blocking-a" native /><ImagePreview recordId="blocking-b" native />
        <FilesPreviewIconSlot recordId="queued-cover" preview={{ entries: [file], totalCount: 1, hasFiles: true, hasFolders: false }} native active visible fallback={null} />
        <ImagePreview recordId="after-cover" native />
      </>);
      const targets = view.container.children;
      const visibility = (visible: boolean, ...nodes: Element[]) => act(() => observe(nodes.map(target => ({ target, isIntersecting: visible })) as IntersectionObserverEntry[], {} as IntersectionObserver));
      visibility(true, targets[0], targets[1]);
      visibility(true, targets[2], targets[3]);
      const cover = targets[2].querySelector('img')!;
      expect(cover.hasAttribute('src')).toBe(false);
      visibility(false, targets[2]);
      fireEvent.error(targets[0].querySelector('img')!);
      await waitFor(() => expect(targets[3].querySelector('img')?.src).toContain('/after-cover?'));
      expect(cover.hasAttribute('src')).toBe(false);
      visibility(true, targets[2]);
      fireEvent.load(targets[1].querySelector('img')!);
      await waitFor(() => expect(cover.getAttribute('src')).toBe('nami-media://localhost/image/queued-cover?w=44&h=44&v=123&fit=cover&trim=1'));
    } finally { vi.stubGlobal('IntersectionObserver', previous); }
  });

  it('bounds waiting keys and drains overflow without a new intersection or scroll', async () => {
    const view = render(<>{Array.from({ length: 23 }, (_, i) => <ImagePreview key={i} recordId={`saturated-${i}`} native />)}</>);
    const started = () => Array.from(view.container.querySelectorAll<HTMLImageElement>('img[src]'));
    expect(started()).toHaveLength(2);
    expect(view.container.querySelectorAll('[data-thumb-blocked]')).toHaveLength(5);
    const finished = new Set<HTMLImageElement>();
    while (finished.size < 23) {
      const batch = started().filter(img => !finished.has(img));
      expect(batch.length).toBeGreaterThan(0);
      expect(batch.length).toBeLessThanOrEqual(2);
      await act(async () => { for (const img of batch) { finished.add(img); fireEvent.load(img); } });
    }
    expect(view.container.querySelector('[data-thumb-blocked]')).toBeNull();
  });
});

describe('note title clear button, detail-only PageUp/PageDown scrolling, and global Home/End blocking', () => {
  it('renders a clear button in the note title input that clears the title without losing focus or deleting the record', async () => {
    records = [
      { id: 'empty-note', kind: 'text', text: 'Body stays intact', date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'titled-note', kind: 'text', text: 'Second body', title: 'Very long existing note title', date: '2026-11-16T11:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('empty-note')).toBeTruthy());

    // 1) Empty title -> clear button is hidden.
    fireEvent.contextMenu(row('empty-note'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const emptyEditor = await screen.findByRole('dialog', { name: 'Note' });
    const emptyTitle = within(emptyEditor).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    expect(within(emptyEditor).queryByRole('button', { name: 'Clear title' })).toBeNull();

    // Typing a title reveals the clear button; clicking it clears only the title and keeps focus in the input.
    fireEvent.change(emptyTitle, { target: { value: 'Temporary title' } });
    const clearEmptyBtn = within(emptyEditor).getByRole<HTMLButtonElement>('button', { name: 'Clear title' });
    expect(clearEmptyBtn.tabIndex).toBe(-1);
    const downEvent = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
    clearEmptyBtn.dispatchEvent(downEvent);
    expect(downEvent.defaultPrevented).toBe(true);
    fireEvent.click(clearEmptyBtn);
    expect(emptyTitle.value).toBe('');
    expect(document.activeElement).toBe(emptyTitle);
    expect(within(emptyEditor).queryByRole('button', { name: 'Clear title' })).toBeNull();
    expect(within(emptyEditor).getByRole('button', { name: 'Save' }).className).not.toContain('clipboard-editor-danger-action');

    fireEvent.click(within(emptyEditor).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    // 2) Pre-populated note title -> clear button visible, clears title without saving until user confirms, Save does not delete.
    fireEvent.contextMenu(row('titled-note'));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const titledEditor = await screen.findByRole('dialog', { name: 'Note' });
    const titledInput = within(titledEditor).getByRole<HTMLInputElement>('textbox', { name: 'Title' });
    expect(titledInput.value).toBe('Very long existing note title');
    const clearTitledBtn = within(titledEditor).getByRole('button', { name: 'Clear title' });
    fireEvent.click(clearTitledBtn);
    expect(titledInput.value).toBe('');
    expect(document.activeElement).toBe(titledInput);
    expect(within(titledEditor).queryByRole('button', { name: 'Clear title' })).toBeNull();
    expect(calls('clipboard_record_update')).toHaveLength(0);
    fireEvent.click(within(titledEditor).getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({
      recordId: 'titled-note',
      action: 'edit',
      title: '',
      text: 'Second body',
    });
  });

  it('strictly blocks PageUp/PageDown scrolling in the record list and forwards them to the detail pane (portable + native)', async () => {
    bridge.snapshot.capabilities.nativeHistory = false;
    records = [
      { id: 'long-1', kind: 'text', text: 'Line of long detail text\n'.repeat(60), date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'long-2', kind: 'text', text: 'Second item text', date: '2026-11-16T11:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_detail') {
        const targetId = (args as { recordId: string }).recordId;
        const found = records.find(({ id }) => id === targetId)!;
        return { ...found, title: found.title ?? '', width: null, height: null, size: null, characterCount: found.text.length, files: [] };
      }
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(row('long-1')).toBeTruthy());

    const listScroller = document.querySelector<HTMLElement>('.clipboard-panel .history-list')!;
    Object.defineProperties(listScroller, { clientHeight: { value: 120, configurable: true }, scrollHeight: { value: 600, configurable: true } });
    const searchInput = screen.getByRole<HTMLInputElement>('searchbox', { name: 'Search clipboard' });
    const firstRowBtn = row('long-1').querySelector<HTMLButtonElement>('.history-row-select')!;

    // Detail closed: PageDown/PageUp from row or search input are prevented and do not scroll list or forward; Alt+ArrowDown does not scroll list or forward.
    firstRowBtn.focus();
    const closedRowDown = new KeyboardEvent('keydown', { key: 'PageDown', code: 'PageDown', bubbles: true, cancelable: true });
    firstRowBtn.dispatchEvent(closedRowDown);
    expect(closedRowDown.defaultPrevented).toBe(true);
    expect(listScroller.scrollTop).toBe(0);
    fireEvent.keyDown(firstRowBtn, { key: 'ArrowDown', code: 'ArrowDown', altKey: true });
    expect(listScroller.scrollTop).toBe(0);
    searchInput.focus();
    fireEvent.change(searchInput, { target: { value: 'long' } });
    const closedSearchAltDown = new KeyboardEvent('keydown', { key: 'ArrowDown', code: 'ArrowDown', altKey: true, bubbles: true, cancelable: true });
    searchInput.dispatchEvent(closedSearchAltDown);
    expect(closedSearchAltDown.defaultPrevented).toBe(false);
    fireEvent.change(searchInput, { target: { value: '' } });
    const closedSearchDown = new KeyboardEvent('keydown', { key: 'PageDown', code: 'PageDown', bubbles: true, cancelable: true });
    searchInput.dispatchEvent(closedSearchDown);
    expect(closedSearchDown.defaultPrevented).toBe(true);
    expect(listScroller.scrollTop).toBe(0);
    expect(calls('clipboard_detail_action_trigger')).toHaveLength(0);

    // Portable / embedded detail open: PageDown/PageUp and Alt+ArrowDown/ArrowUp from list row and search input scroll detail by 85% (including repeat), never list.
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    const detailPane = await screen.findByRole('region', { name: 'Clipboard preview' });
    await waitFor(() => expect(detailPane.querySelector('.clipboard-detail-text')?.textContent).toContain('Line of long detail text'));
    const detailScroller = detailPane.querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(detailScroller, { clientHeight: { value: 120, configurable: true }, scrollHeight: { value: 600, configurable: true } });

    firstRowBtn.focus();
    fireEvent.keyDown(firstRowBtn, { key: 'PageDown', code: 'PageDown' });
    expect(listScroller.scrollTop).toBe(0);
    expect(detailScroller.scrollTop).toBe(102);

    fireEvent.keyDown(firstRowBtn, { key: 'ArrowDown', code: 'ArrowDown', altKey: true, repeat: true });
    expect(listScroller.scrollTop).toBe(0);
    expect(detailScroller.scrollTop).toBe(204);

    searchInput.focus();
    fireEvent.keyDown(searchInput, { key: 'PageUp', code: 'PageUp' });
    expect(listScroller.scrollTop).toBe(0);
    expect(detailScroller.scrollTop).toBe(102);

    fireEvent.keyDown(searchInput, { key: 'ArrowUp', code: 'ArrowUp', altKey: true });
    expect(listScroller.scrollTop).toBe(0);
    expect(detailScroller.scrollTop).toBe(0);

    // Embedded translate view inside detail pane also scrolls on Alt+ArrowDown forwarded from list.
    await windowState({ clipboardDetailTranslate: true });
    await waitFor(() => expect(detailPane.querySelector('.clipboard-translate-result')).toBeTruthy(), { timeout: 3000 });
    const translateScroller = detailPane.querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(translateScroller, { clientHeight: { value: 100, configurable: true }, scrollHeight: { value: 500, configurable: true } });
    firstRowBtn.focus();
    fireEvent.keyDown(firstRowBtn, { key: 'ArrowDown', code: 'ArrowDown', altKey: true });
    expect(translateScroller.scrollTop).toBe(85);
    expect(listScroller.scrollTop).toBe(0);

    // macOS dual-webview mode (nativeHistory = true): PageDown/PageUp and Alt+ArrowDown/ArrowUp invoke clipboard_detail_action_trigger.
    const nativeBtn = row('long-1').querySelector<HTMLButtonElement>('.history-row-select')!;
    expect(nativeBtn).toBeTruthy();
    const { cleanup } = await import('@testing-library/react');
    cleanup();
    bridge.snapshot.capabilities.nativeHistory = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    await mount('clipboard');
    await waitFor(() => expect(row('long-1')).toBeTruthy());
    const listRowNative = row('long-1').querySelector<HTMLButtonElement>('.history-row-select')!;
    listRowNative.focus();
    fireEvent.keyDown(listRowNative, { key: 'PageDown', code: 'PageDown' });
    fireEvent.keyDown(listRowNative, { key: 'PageUp', code: 'PageUp' });
    fireEvent.keyDown(listRowNative, { key: 'ArrowDown', code: 'ArrowDown', altKey: true });
    fireEvent.keyDown(listRowNative, { key: 'ArrowUp', code: 'ArrowUp', altKey: true });
    expect(calls('clipboard_detail_action_trigger').slice(-4).map((entry) => entry[1])).toEqual([
      { action: 'pageDown' },
      { action: 'pageUp' },
      { action: 'pageDown' },
      { action: 'pageUp' },
    ]);
  });

  it('globally blocks Home and End across list, search input, scrollbar, detail, and editor', async () => {
    bridge.snapshot.capabilities.nativeHistory = false;
    records = [
      { id: 'rec-a', kind: 'text', text: 'First long record\n'.repeat(40), date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'rec-b', kind: 'text', text: 'Second record', date: '2026-11-16T11:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('rec-a')).toBeTruthy());

    const listScroller = document.querySelector<HTMLElement>('.clipboard-panel .history-list')!;
    Object.defineProperties(listScroller, { clientHeight: { value: 100, configurable: true }, scrollHeight: { value: 500, configurable: true } });
    listScroller.scrollTop = 200;
    fireEvent.scroll(listScroller);

    const searchInput = screen.getByRole<HTMLInputElement>('searchbox', { name: 'Search clipboard' });
    const rowBtn = row('rec-a').querySelector<HTMLButtonElement>('.history-row-select')!;
    const scrollbar = document.querySelector<HTMLElement>('.clipboard-panel [role=scrollbar]')!;

    for (const target of [searchInput, rowBtn, scrollbar]) {
      act(() => target.focus());
      for (const key of ['Home', 'End'] as const) {
        const evt = new KeyboardEvent('keydown', { key, code: key, bubbles: true, cancelable: true });
        target.dispatchEvent(evt);
        expect(evt.defaultPrevented).toBe(true);
      }
    }
    expect(listScroller.scrollTop).toBe(200);
    expect(document.activeElement).toBe(scrollbar);

    // Detail container also ignores Home/End.
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    const detailPane = await screen.findByRole('region', { name: 'Clipboard preview' });
    const detailScroller = detailPane.querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(detailScroller, { clientHeight: { value: 120, configurable: true }, scrollHeight: { value: 600, configurable: true } });
    detailScroller.scrollTop = 150;
    act(() => detailPane.focus());
    for (const key of ['Home', 'End'] as const) {
      const evt = new KeyboardEvent('keydown', { key, code: key, bubbles: true, cancelable: true });
      detailPane.dispatchEvent(evt);
      expect(evt.defaultPrevented).toBe(true);
    }
    expect(detailScroller.scrollTop).toBe(150);
  });

  it('keeps single ArrowDown/ArrowUp 0ms immediate while coalescing event.repeat preview selects per animation frame and flushing on keyup', async () => {
    bridge.snapshot.capabilities.nativeHistory = false;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'r1';
    records = [
      { id: 'r1', kind: 'text', text: 'Record 1', date: '2026-11-16T12:04:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'r2', kind: 'text', text: 'Record 2', date: '2026-11-16T12:03:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'r3', kind: 'text', text: 'Record 3', date: '2026-11-16T12:02:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'r4', kind: 'text', text: 'Record 4', date: '2026-11-16T12:01:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('r1')).toBeTruthy());

    const rowBtn = (id: string) => row(id).querySelector<HTMLButtonElement>('.history-row-select')!;
    act(() => rowBtn('r1').focus());

    // Single (non-repeat) ArrowDown triggers clipboard_details_select immediately (0ms).
    const baseSelectCalls = calls('clipboard_details_select').length;
    fireEvent.keyDown(rowBtn('r1'), { key: 'ArrowDown', code: 'ArrowDown', repeat: false });
    expect(calls('clipboard_details_select')).toHaveLength(baseSelectCalls + 1);
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'r2' });

    // Multiple repeat ArrowDown ticks within the same frame coalesce to the last target.
    fireEvent.keyDown(rowBtn('r2'), { key: 'ArrowDown', code: 'ArrowDown', repeat: true });
    fireEvent.keyDown(rowBtn('r3'), { key: 'ArrowDown', code: 'ArrowDown', repeat: true });
    expect(calls('clipboard_details_select')).toHaveLength(baseSelectCalls + 1);
    expect(document.activeElement).toBe(rowBtn('r4'));
    expect(rowBtn('r4').getAttribute('aria-current')).toBe('true');

    await flushFrames();
    expect(calls('clipboard_details_select')).toHaveLength(baseSelectCalls + 2);
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'r4' });
    await waitFor(() => expect(row('r4').classList.contains('selected')).toBe(true));

    // Repeat ArrowUp ticks flush immediately on ArrowUp keyup without waiting for the next frame.
    fireEvent.keyDown(rowBtn('r4'), { key: 'ArrowUp', code: 'ArrowUp', repeat: true });
    fireEvent.keyDown(rowBtn('r3'), { key: 'ArrowUp', code: 'ArrowUp', repeat: true });
    expect(calls('clipboard_details_select')).toHaveLength(baseSelectCalls + 2);

    fireEvent.keyUp(window, { key: 'ArrowUp', code: 'ArrowUp' });
    expect(calls('clipboard_details_select')).toHaveLength(baseSelectCalls + 3);
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'r2' });
  });

  it('locks hover on list Translate until any mouse click, sibling blur, keyboard move, or exit, and does not lock from Detail button', async () => {
    bridge.snapshot.capabilities.nativeHistory = false;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'rec-a';
    records = [
      { id: 'rec-a', kind: 'text', text: 'Translate this sentence please.', date: '2026-12-01T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
      { id: 'rec-b', kind: 'text', text: 'Underlying second record', date: '2026-12-01T11:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false },
    ];
    let finishTranslate: (() => void) | null = null;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_record_process') {
        const recordId = (args as { recordId: string }).recordId;
        return new Promise<void>((resolve) => {
          finishTranslate = () => {
            void windowState({
              clipboardDetailVisible: true,
              clipboardDetailTranslate: true,
              clipboardDetailId: recordId,
            }).then(() => resolve());
          };
        });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(row('rec-a')).toBeTruthy());

    // 1) Right-click rec-a -> Translate: hover stays locked across processing AND open translate view until user clicks or blurs.
    fireEvent.mouseMove(row('rec-a'), { clientX: 80, clientY: 140 });
    fireEvent.contextMenu(row('rec-a'), { clientX: 80, clientY: 140 });
    const translateItem = await screen.findByRole('menuitem', { name: 'Translate' });
    const selectCountBefore = calls('clipboard_details_select').length;

    fireEvent.click(translateItem, { detail: 1, clientX: 110, clientY: 220 });
    expect(calls('clipboard_record_process').at(-1)?.[1]).toEqual({ recordId: 'rec-a', action: 'translate' });
    expect(row('rec-a').classList.contains('selected')).toBe(true);

    await act(async () => { finishTranslate?.(); });
    fireEvent.mouseMove(row('rec-b'), { clientX: 140, clientY: 230 });
    fireEvent.mouseMove(row('rec-b'), { clientX: 185, clientY: 245 });
    await flushFrames();
    expect(calls('clipboard_details_select')).toHaveLength(selectCountBefore);
    expect(row('rec-a').classList.contains('selected')).toBe(true);

    // 2) Clicking ANY non-row UI element (e.g. search input) immediately unlocks hover.
    const searchInput = screen.getByRole('searchbox', { name: 'Search clipboard' });
    fireEvent.mouseDown(searchInput);
    fireEvent.click(searchInput);
    fireEvent.mouseMove(row('rec-b'), { clientX: 195, clientY: 255 });
    await flushFrames();
    expect(calls('clipboard_details_select')).toHaveLength(selectCountBefore + 1);
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'rec-b' });
    expect(row('rec-b').classList.contains('selected')).toBe(true);
    await windowState({ clipboardDetailTranslate: false, clipboardDetailId: 'rec-b' });

    // 3) Re-opening Translate via menu and clicking inside sibling Detail WebView (window blur) immediately unlocks hover.
    fireEvent.mouseMove(row('rec-a'), { clientX: 80, clientY: 140 });
    fireEvent.contextMenu(row('rec-a'), { clientX: 80, clientY: 140 });
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Translate' }), { detail: 1, clientX: 110, clientY: 220 });
    await act(async () => { finishTranslate?.(); });
    const selectBeforeBlur = calls('clipboard_details_select').length;

    fireEvent(window, new Event('blur'));
    fireEvent.mouseMove(row('rec-b'), { clientX: 160, clientY: 240 });
    await flushFrames();
    expect(calls('clipboard_details_select')).toHaveLength(selectBeforeBlur + 1);
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'rec-b' });
    await windowState({ clipboardDetailTranslate: false, clipboardDetailId: 'rec-b' });

    // 4) ArrowDown overrides lock at 0ms, and exiting translate view unlocks + rearms resting pointer.
    fireEvent.mouseMove(row('rec-a'), { clientX: 80, clientY: 140 });
    fireEvent.contextMenu(row('rec-a'), { clientX: 80, clientY: 140 });
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Translate' }), { detail: 1, clientX: 110, clientY: 220 });
    await act(async () => { finishTranslate?.(); });
    const selectBeforeKey = calls('clipboard_details_select').length;

    const rowABtn = row('rec-a').querySelector<HTMLButtonElement>('.history-row-select')!;
    act(() => rowABtn.focus());
    fireEvent.keyDown(rowABtn, { key: 'ArrowDown', code: 'ArrowDown' });
    expect(calls('clipboard_details_select')).toHaveLength(selectBeforeKey + 1);
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'rec-b' });

    // 5) Opening translate view directly via Detail pane button (snapshot change without list processRecord) does NOT lock left hover.
    await windowState({ clipboardDetailVisible: true, clipboardDetailTranslate: true, clipboardDetailId: 'rec-a' });
    const selectBeforeDetailButton = calls('clipboard_details_select').length;
    fireEvent.mouseMove(row('rec-b'), { clientX: 170, clientY: 250 });
    await flushFrames();
    expect(calls('clipboard_details_select')).toHaveLength(selectBeforeDetailButton + 1);
    expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'rec-b' });
  });
});

describe('clipboard clear history dialog and shortcut', () => {
  it('opens the confirm dialog from toolbar button and Option+Command+Backspace, applies group scope, and reports errors via top feedback toast', async () => {
    records = [
      { id: 'rec-plain', kind: 'text', text: 'Plain item', date: '2026-11-16T12:00:00Z', isFavorite: false, isPinned: false },
      { id: 'rec-bm', kind: 'text', text: 'Tagged item', date: '2026-11-16T11:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
      { id: 'rec-pin', kind: 'text', text: 'Pinned item', date: '2026-11-16T10:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: true },
    ];
    let applyCall = 0;

    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_clear_apply') {
        applyCall += 1;
        if (applyCall === 1) {
          return { removed: 2, reclaimedBytes: 128, cacheCleared: false, mediaCleanupFailed: false, deletedGroups: 0 };
        }
        if (applyCall === 2) {
          return { removed: 1, reclaimedBytes: 64, cacheCleared: false, mediaCleanupFailed: false, deletedGroups: 0 };
        }
        if (applyCall === 3) {
          return { removed: 1, reclaimedBytes: 64, cacheCleared: false, mediaCleanupFailed: false, deletedGroups: 0 };
        }
        throw 'clear_failed';
      }
      return original(name, args);
    });

    await mount('clipboard');
    const clearButton = screen.getByRole<HTMLButtonElement>('button', { name: 'Clear History' });
    expect(clearButton.disabled).toBe(false);

    // 1. In "All" group, clicking clear opens a simple 2-button confirmation (no pinned-deletion option);
    // Cancel dismisses without invoking apply, and Clear invokes apply with { kind: null, bookmarkId: null }.
    fireEvent.click(clearButton);
    const dialogCancel = await screen.findByRole('alertdialog', { name: 'Clear Clipboard History?' });
    expect(dialogCancel.textContent).toContain('Cleared records cannot be recovered. Pinned items will be kept.');
    expect(within(dialogCancel).getAllByRole('button').map((btn) => btn.childNodes[0]?.textContent)).toEqual(['Cancel', 'Clear']);
    expect([...within(dialogCancel).getByRole('button', { name: 'Cancel' }).querySelectorAll('kbd')].map((el) => el.textContent)).toEqual(['Esc']);
    expect([...within(dialogCancel).getByRole('button', { name: 'Clear' }).querySelectorAll('kbd')].map((el) => el.textContent)).toEqual(['↵']);
    fireEvent.click(within(dialogCancel).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('clipboard_clear_apply')).toHaveLength(0);

    fireEvent.click(clearButton);
    const dialogAll = await screen.findByRole('alertdialog', { name: 'Clear Clipboard History?' });
    fireEvent.click(within(dialogAll).getByRole('button', { name: 'Clear' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    await waitFor(() => expect(screen.getByRole('region', { name: 'Clipboard' }).hasAttribute('inert')).toBe(false));
    expect(calls('clipboard_clear_apply')).toEqual([
      ['clipboard_clear_apply', { kind: null, bookmarkId: null }],
    ]);
    await waitFor(() => expect(screen.getByText('History cleared')).toBeTruthy());

    // 2. Switch to "Text" type group and trigger via Option+Command+Backspace -> opens group-scoped dialog, Enter applies.
    fireEvent.click(filterTrigger());
    fireEvent.click(document.querySelector<HTMLButtonElement>('[data-filter-option="text"]')!);
    await waitFor(() => expect(filterTrigger().dataset.filter).toBe('text'));
    const searchInput = screen.getByRole<HTMLInputElement>('searchbox');
    searchInput.focus();
    fireEvent.keyDown(searchInput, { key: 'Backspace', code: 'Backspace', metaKey: true, altKey: true });
    const dialogText = await screen.findByRole('alertdialog', { name: 'Clear “Text”?' });
    expect(dialogText.textContent).toContain('Cleared records in this group cannot be recovered. Pinned items will be kept.');
    fireEvent.keyDown(window, { key: 'Enter' });
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('clipboard_clear_apply').at(-1)).toEqual([
      'clipboard_clear_apply',
      { kind: 'text', bookmarkId: null },
    ]);
    await waitFor(() => expect(screen.getByText('Group cleared')).toBeTruthy());

    // 3. Switch to a bookmark group and click clear -> opens dialog scoped to that bookmark group.
    fireEvent.click(filterTrigger());
    fireEvent.click(document.querySelector<HTMLButtonElement>('[data-filter-option="bookmark:bm-1"]')!);
    await waitFor(() => expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1'));
    fireEvent.click(clearButton);
    const dialogBm = await screen.findByRole('alertdialog', { name: 'Clear “Tag 1”?' });
    fireEvent.click(within(dialogBm).getByRole('button', { name: 'Clear' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('clipboard_clear_apply').at(-1)).toEqual([
      'clipboard_clear_apply',
      { kind: null, bookmarkId: 'bm-1' },
    ]);
    await waitFor(() => expect(screen.getByText('Group cleared')).toBeTruthy());

    // 4. Backend error closes dialog and shows failure toast.
    fireEvent.click(clearButton);
    const dialogErr = await screen.findByRole('alertdialog', { name: 'Clear “Tag 1”?' });
    fireEvent.click(within(dialogErr).getByRole('button', { name: 'Clear' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    await waitFor(() => expect(screen.getByText('Couldn’t clear history')).toBeTruthy());

    // 5. When only pinned items remain in the current group -> shows empty toast without opening dialog.
    records = [
      { id: 'only-pin', kind: 'text', text: 'Pinned only', date: '2026-11-16T12:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: true },
    ];
    await emit('clipboard_changed', 100);
    await waitFor(() => expect(listRows()).toHaveLength(1));
    fireEvent.click(clearButton);
    await waitFor(() => expect(screen.getByText('No records to clear')).toBeTruthy());
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // 6. While a search query is active, confirming clear when backend reports removed: 0 shows empty toast.
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_clear_apply') {
        return { removed: 0, reclaimedBytes: 0, cacheCleared: false, mediaCleanupFailed: false, deletedGroups: 0 };
      }
      return original(name, args);
    });
    fireEvent.change(searchInput, { target: { value: 'Pinned' } });
    await waitFor(() => expect(listRows()).toHaveLength(1));
    fireEvent.click(clearButton);
    const dialogSearch = await screen.findByRole('alertdialog', { name: 'Clear “Tag 1”?' });
    fireEvent.click(within(dialogSearch).getByRole('button', { name: 'Clear' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    await waitFor(() => expect(screen.getByText('No records to clear')).toBeTruthy());
  });

  it('disables the clear button and ignores Option+Command+Backspace when the current group is empty', async () => {
    records = [];
    await mount('clipboard');
    const clearButton = screen.getByRole<HTMLButtonElement>('button', { name: 'Clear History' });
    await waitFor(() => expect(clearButton.disabled).toBe(true));

    const searchInput = screen.getByRole<HTMLInputElement>('searchbox');
    searchInput.focus();
    fireEvent.keyDown(searchInput, { key: 'Backspace', code: 'Backspace', metaKey: true, altKey: true });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('clipboard_clear_apply')).toHaveLength(0);
  });
});

describe('overlay suppression for quick-paste modifier hints', () => {
  it('suppresses quick-paste badges while filter menu, shortcuts panel, context menu, or dialogs are open on macOS and Windows', async () => {
    records = [
      { id: 'pin-1', kind: 'text', text: 'Pinned item', date: '2026-11-16T12:00:00Z', isFavorite: false, isPinned: true },
      { id: 'ord-1', kind: 'text', text: 'Ordinary item', date: '2026-11-16T11:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(2));

    const badges = () => document.querySelectorAll('.clipboard-quick-paste-hint');
    const holdMeta = () => fireEvent.keyDown(window, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    const releaseMeta = () => fireEvent.keyUp(window, { key: 'Meta', code: 'MetaLeft', metaKey: false });

    // Baseline: holding Meta with no overlay displays badges.
    holdMeta();
    expect(badges()).toHaveLength(2);

    // 1) Pressing ⌘K to open Shortcuts panel immediately clears badges, and holding Meta again while open keeps them hidden.
    fireEvent.keyDown(window, { key: 'k', code: 'KeyK', metaKey: true });
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    expect(badges()).toHaveLength(0);
    holdMeta();
    expect(badges()).toHaveLength(0);
    // Releasing a non-modifier key while Meta is held inside an overlay must not re-enable badges.
    fireEvent.keyUp(window, { key: 'k', code: 'KeyK', metaKey: true });
    expect(badges()).toHaveLength(0);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull());
    // Closing while Meta was never validly armed must not flash badges.
    expect(badges()).toHaveLength(0);

    // 2) Filter / tag popover suppresses badges both when already held and when pressed while open.
    holdMeta();
    expect(badges()).toHaveLength(2);
    fireEvent.click(document.querySelector<HTMLButtonElement>('.history-filter-trigger')!);
    expect(screen.getByRole('dialog', { name: 'Filter records' })).toBeTruthy();
    expect(badges()).toHaveLength(0);
    holdMeta();
    expect(badges()).toHaveLength(0);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Filter records' })).toBeNull());
    expect(badges()).toHaveLength(0);

    // 3) Context menu suppresses badges and does not flash on close even if Meta was used inside the menu.
    fireEvent.contextMenu(row('ord-1'), { clientX: 80, clientY: 120 });
    expect(await screen.findByRole('menu')).toBeTruthy();
    holdMeta();
    expect(badges()).toHaveLength(0);
    fireEvent.keyUp(window, { key: 'c', code: 'KeyC', metaKey: true });
    expect(badges()).toHaveLength(0);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(badges()).toHaveLength(0);

    // 4) Modal dialog (Delete confirmation on pinned item): pressing Meta+A / keyup A inside modal keeps badges hidden even after cancel.
    clickRowMenu('pin-1', 'Delete');
    expect(await screen.findByRole('alertdialog', { name: 'Delete This Record?' })).toBeTruthy();
    holdMeta();
    fireEvent.keyDown(window, { key: 'a', code: 'KeyA', metaKey: true });
    fireEvent.keyUp(window, { key: 'a', code: 'KeyA', metaKey: true });
    expect(badges()).toHaveLength(0);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(badges()).toHaveLength(0);
    releaseMeta();

    // 5) Fresh deliberate Meta hold after all overlays close restores badges normally.
    holdMeta();
    expect(badges()).toHaveLength(2);
    releaseMeta();
    expect(badges()).toHaveLength(0);
  });

  it('suppresses Ctrl quick-paste badges on Windows while filter popover or shortcutsDisabled is active', async () => {
    bridge.snapshot.capabilities.platform = 'windows';
    bridge.snapshot.capabilities.primaryModifier = 'control';
    bridge.snapshot.capabilities.nativeHistory = false;
    records = [
      { id: 'win-1', kind: 'text', text: 'Windows item', date: '2026-11-16T12:00:00Z', isFavorite: false, isPinned: false },
    ];
    await mount('clipboard');
    await waitFor(() => expect(listRows()).toHaveLength(1));

    const badges = () => document.querySelectorAll('.clipboard-quick-paste-hint');
    fireEvent.keyDown(window, { key: 'Control', code: 'ControlLeft', ctrlKey: true });
    expect(badges()).toHaveLength(1);

    fireEvent.click(document.querySelector<HTMLButtonElement>('.history-filter-trigger')!);
    expect(screen.getByRole('dialog', { name: 'Filter records' })).toBeTruthy();
    expect(badges()).toHaveLength(0);
    fireEvent.keyDown(window, { key: 'Control', code: 'ControlLeft', ctrlKey: true });
    expect(badges()).toHaveLength(0);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Filter records' })).toBeNull());

    // Windows WebView2 emits Control repeat:true while held; dismissing an overlay must not flash badges on repeat.
    fireEvent.keyDown(window, { key: 'Control', code: 'ControlLeft', ctrlKey: true, repeat: true });
    expect(badges()).toHaveLength(0);
    // Fresh non-repeat Control press restores badges cleanly.
    fireEvent.keyDown(window, { key: 'Control', code: 'ControlLeft', ctrlKey: true, repeat: false });
    expect(badges()).toHaveLength(1);
    fireEvent.keyUp(window, { key: 'Control', code: 'ControlLeft', ctrlKey: false });

    await emit('shortcuts_disabled_changed', true);
    fireEvent.keyDown(window, { key: 'Control', code: 'ControlLeft', ctrlKey: true });
    expect(badges()).toHaveLength(0);
    expect(row('win-1').querySelector('.history-row-select')?.getAttribute('aria-keyshortcuts')).toBeNull();
  });
});

describe('paced continuous hold-delete and boundaries', () => {
  const stepTime = async (ms: number) => {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(ms);
    });
  };

  const allDeletedIdsSent = () => [
    ...calls('clipboard_record_update')
      .filter(([, args]) => (args as { action?: string })?.action === 'delete')
      .map(([, args]) => (args as { recordId: string }).recordId),
    ...calls('clipboard_records_delete_batch')
      .flatMap(([, args]) => (args as { recordIds: string[] }).recordIds),
  ];

  it('optimistically removes records while coalescing backend deletes into batches, suppresses quick-paste badges mid-burst, defers external requeries, and stops cleanly on protected records', async () => {
    const pendingBatch = { release: null as (() => void) | null };

    try {
      records = [
        { id: 'pin-1', kind: 'text', text: 'Pinned 1', date: '2026-11-16T12:00:00Z', isFavorite: false, isPinned: true },
        { id: 'ord-1', kind: 'text', text: 'Ordinary 1', date: '2026-11-16T11:59:00Z', isFavorite: false, isPinned: false },
        { id: 'ord-2', kind: 'text', text: 'Ordinary 2', date: '2026-11-16T11:58:00Z', isFavorite: false, isPinned: false },
        { id: 'ord-3', kind: 'text', text: 'Tagged item', date: '2026-11-16T11:57:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false },
      ];
      bridge.snapshot.bookmarkGroups = [{ id: 'bm-1', name: 'Saved', color: 'amber', position: 0, createdAt: 1 }];
      bridge.snapshot.window.clipboardDetailVisible = true;
      bridge.snapshot.window.clipboardDetailId = 'ord-1';
      queryHandler = async () => {
        const pinned = records.filter((item) => item.isPinned);
        const unpinned = records.filter((item) => !item.isPinned);
        return {
          records: [...pinned, ...unpinned.slice(0, 50)],
          cursor: unpinned.length > 50 ? { pinned: false, createdAt: 1, sequence: 1 } : null,
          hasMore: unpinned.length > 50,
          totalRecords: records.length,
        };
      };

      const originalInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name, args) => {
        if (name === 'clipboard_records_delete_batch') {
          await new Promise<void>((resolve) => { pendingBatch.release = resolve; });
          return originalInvoke(name, args);
        }
        return originalInvoke(name, args);
      });

      await mount('clipboard');
      await waitFor(() => expect(row('ord-1')).toBeTruthy());
      vi.useFakeTimers();

      const row1Btn = row('ord-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => row1Btn.focus());
      const queriesBefore = calls('clipboard_query').length;

      // Hold Meta to show quick-paste 1-9 badges before deleting.
      fireEvent.keyDown(window, { key: 'Meta', code: 'MetaLeft', metaKey: true, repeat: false });
      expect(document.querySelectorAll('[data-quick-hint]').length).toBeGreaterThan(0);

      // Stray unarmed repeat is still ignored.
      fireEvent.keyDown(row1Btn, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      expect(allDeletedIdsSent()).toEqual([]);

      // Step 1: initial deliberate keydown removes ord-1 immediately (0ms) and dispatches single delete.
      await act(async () => {
        fireEvent.keyDown(row1Btn, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      expect(document.querySelector('[data-record-id="ord-1"]')).toBeNull();
      expect(allDeletedIdsSent()).toEqual(['ord-1']);
      expect(calls('clipboard_query')).toHaveLength(queriesBefore);
      const initialToast = document.querySelector('.clipboard-feedback-toast');
      expect(initialToast).toBeTruthy();
      const detailSelectsAfterStep1 = calls('clipboard_details_select').length;

      // Step 2: first OS repeat immediately starts hold-delete without extra initial delay,
      // hides 1-9 quick-paste badges & aria-keyshortcuts mid-burst, and removes ord-2 optimistically.
      await stepTime(40);
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });
      expect(document.querySelector('[data-record-id="ord-2"]')).toBeNull();
      expect(document.querySelectorAll('[data-quick-hint]')).toHaveLength(0);
      expect(document.querySelectorAll('.history-row-select[aria-keyshortcuts]')).toHaveLength(0);
      expect(calls('clipboard_details_select')).toHaveLength(detailSelectsAfterStep1);

      // External clipboard_changed arriving mid-burst is deferred until settle (zero mid-burst requery).
      await emit('clipboard_changed', 999);
      expect(calls('clipboard_query')).toHaveLength(queriesBefore);

      // Step 3: next OS repeat after 75ms (< 80ms batch window!) arms step timer for remaining 5ms,
      // then advancing 10ms triggers Step 3 BEFORE ord-2 flushes so ord-2 & ord-3 (tagged but unpinned) coalesce into ONE batch IPC!
      // Because ord-3 is the last ordinary record, hold stops cleanly on the pinned boundary (pin-1) WITHOUT opening alertdialog,
      // flushes the queued batch, restores quick-paste badges, focuses pin-1, and syncs detail ONCE.
      await stepTime(75);
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });
      await stepTime(10);
      expect(document.querySelector('[data-record-id="ord-3"]')).toBeNull();
      expect(screen.queryByRole('alertdialog')).toBeNull();
      expect(row('pin-1')).toBeTruthy();
      expect(document.activeElement).toBe(row('pin-1').querySelector('.history-row-select'));
      expect(document.querySelectorAll('[data-quick-hint]').length).toBeGreaterThan(0);
      expect(calls('clipboard_details_select')).toHaveLength(detailSelectsAfterStep1 + 1);
      expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'pin-1' });
      expect(document.querySelector('.clipboard-feedback-toast')).toBe(initialToast);

      expect(allDeletedIdsSent()).toEqual(['ord-1', 'ord-2', 'ord-3']);
      expect(calls('clipboard_records_delete_batch')).toHaveLength(1);
      expect(calls('clipboard_records_delete_batch')[0]?.[1]).toEqual({ recordIds: ['ord-2', 'ord-3'] });
      expect(pendingBatch.release).not.toBeNull();
      expect(calls('clipboard_query')).toHaveLength(queriesBefore);
      await act(async () => {
        pendingBatch.release?.();
        pendingBatch.release = null;
        await Promise.resolve();
      });
      await stepTime(10);
      // Exactly ONE replenishment/reconcile query ran after all writes settled.
      expect(calls('clipboard_query').length - queriesBefore).toBe(1);

      // Toast stays mounted past 1250ms from Step 1 because settle refreshed its coalesced lifetime.
      await stepTime(1100);
      expect(document.querySelector('.clipboard-feedback-toast')).toBe(initialToast);
      expect(initialToast?.hasAttribute('data-exiting')).toBe(false);
      await stepTime(400);
      expect(document.querySelector('.clipboard-feedback-toast')).toBeNull();

      // Further repeats while still holding do nothing; releasing and pressing fresh opens confirmation dialog.
      fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      expect(screen.queryByRole('alertdialog')).toBeNull();
      fireEvent.keyUp(window, { key: 'Meta', code: 'MetaLeft', metaKey: false });
      fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
      expect(screen.getByRole('alertdialog', { name: 'Delete This Record?' })).toBeTruthy();
    } finally {
      pendingBatch.release?.();
      vi.useRealTimers();
    }
  });

  it('accelerates smoothly from 80ms to 25ms under default 90ms macOS repeat cadence, coalesces into batch IPCs, and caps overshoot on swallowed keyup', async () => {
    try {
      records = Array.from({ length: 40 }, (_, i) => ({
        id: `acc-${i + 1}`,
        kind: 'text' as const,
        text: `Record ${i + 1}`,
        date: `2026-11-16T11:${String(59 - Math.floor(i / 60)).padStart(2, '0')}:${String(59 - (i % 60)).padStart(2, '0')}Z`,
        isFavorite: false,
        isPinned: false,
      }));

      await mount('clipboard');
      await waitFor(() => expect(row('acc-1')).toBeTruthy());
      vi.useFakeTimers();

      const btn1 = row('acc-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());

      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      expect(document.querySelector('[data-record-id="acc-1"]')).toBeNull();

      // Simulate default macOS KeyRepeat = 90ms for 10 heartbeats (~900ms total):
      // Previously 130ms gate dropped half of them (~5 items); now 80ms -> 25ms acceleration deletes >= 18 items!
      await stepTime(350);
      for (let tick = 0; tick < 10; tick += 1) {
        await act(async () => {
          fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
        });
        await stepTime(90);
      }

      const deletedDuringHold = 40 - listRows().length;
      expect(deletedDuringHold).toBeGreaterThanOrEqual(18);
      expect(calls('clipboard_records_delete_batch').length).toBeGreaterThanOrEqual(1);
      expect(calls('clipboard_record_update').length + calls('clipboard_records_delete_batch').length).toBeLessThan(deletedDuringHold);

      // Simulate macOS swallowed Backspace keyup (no keyup event, just stop heartbeats):
      // Bounded per-heartbeat budget stops automatically with <= 4 extra steps and flushes all pending deletes.
      const countAtStop = 40 - listRows().length;
      await stepTime(400);
      const countAfterIdle = 40 - listRows().length;
      expect(countAfterIdle - countAtStop).toBeLessThanOrEqual(4);
      expect(allDeletedIdsSent()).toHaveLength(countAfterIdle);
      expect(records).toHaveLength(40 - countAfterIdle);
    } finally {
      vi.useRealTimers();
    }
  });

  it('prevents ghost record resurrection via tombstones when switching categories while optimistic deletes are in-flight', async () => {
    const releaseBatch = { fn: null as (() => void) | null };
    try {
      records = [
        { id: 'ghost-1', kind: 'text', text: 'First text', date: '2026-11-16T11:59:00Z', isFavorite: false, isPinned: false },
        { id: 'ghost-2', kind: 'text', text: 'Second text', date: '2026-11-16T11:58:00Z', isFavorite: false, isPinned: false },
        { id: 'ghost-3', kind: 'text', text: 'Third text', date: '2026-11-16T11:57:00Z', isFavorite: false, isPinned: false },
      ];
      const originalInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name, args) => {
        if (name === 'clipboard_record_update' && (args as { action?: string })?.action === 'delete') {
          await new Promise<void>((resolve) => { releaseBatch.fn = resolve; });
          return originalInvoke(name, args);
        }
        return originalInvoke(name, args);
      });

      await mount('clipboard');
      await waitFor(() => expect(row('ghost-1')).toBeTruthy());

      const btn1 = row('ghost-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());
      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      expect(document.querySelector('[data-record-id="ghost-1"]')).toBeNull();

      // Switch to Text filter while ghost-1 delete is still in-flight -> tombstone filter MUST hide ghost-1!
      selectFooterFilter('text');
      await waitFor(() => expect(row('ghost-2')).toBeTruthy());
      expect(document.querySelector('[data-record-id="ghost-1"]')).toBeNull();

      await act(async () => {
        releaseBatch.fn?.();
        releaseBatch.fn = null;
        await Promise.resolve();
      });
      await waitFor(() => expect(records.map(({ id }) => id)).toEqual(['ghost-2', 'ghost-3']));
      expect(document.querySelector('[data-record-id="ghost-1"]')).toBeNull();
    } finally {
      releaseBatch.fn?.();
    }
  });

  it('settles mid-list via idle timeout when Backspace keyup is omitted on macOS, stays armed across slow >550ms initial delays, and stops at both bottom and pinned-section boundaries', async () => {
    try {
      bridge.snapshot.window.clipboardDetailVisible = true;
      bridge.snapshot.window.clipboardDetailId = 'pin-1';
      records = [
        { id: 'pin-1', kind: 'text', text: 'Pinned 1', date: '2026-11-16T12:00:00Z', isFavorite: false, isPinned: true },
        { id: 'pin-2', kind: 'text', text: 'Pinned 2', date: '2026-11-16T11:59:30Z', isFavorite: false, isPinned: true },
        { id: 'ord-1', kind: 'text', text: 'Ordinary 1', date: '2026-11-16T11:59:00Z', isFavorite: false, isPinned: false },
        { id: 'ord-2', kind: 'text', text: 'Ordinary 2', date: '2026-11-16T11:58:00Z', isFavorite: false, isPinned: false },
        { id: 'ord-3', kind: 'text', text: 'Ordinary 3', date: '2026-11-16T11:57:00Z', isFavorite: false, isPinned: false },
        { id: 'ord-4', kind: 'text', text: 'Ordinary 4', date: '2026-11-16T11:56:00Z', isFavorite: false, isPinned: false },
      ];

      await mount('clipboard');
      await waitFor(() => expect(row('pin-1')).toBeTruthy());
      vi.useFakeTimers();

      // 1) Pinned records always require confirmation and never enter hold-delete.
      const pin1Btn = row('pin-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => pin1Btn.focus());
      await act(async () => {
        fireEvent.keyDown(pin1Btn, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      const pinConfirm = screen.getByRole('alertdialog', { name: 'Delete This Record?' });
      fireEvent.click(within(pinConfirm).getByRole('button', { name: 'Cancel' }));
      expect(screen.queryByRole('alertdialog')).toBeNull();
      expect(allDeletedIdsSent()).toEqual([]);
      expect(row('pin-1')).toBeTruthy();
      expect(row('pin-2')).toBeTruthy();

      // 2) Slow OS initial delay (800ms > 550ms pre-refill timer) + mid-list idle-timeout settle
      // (without Backspace keyup, nextTargetId !== null): delete ord-1 (initial) -> ord-2 (repeat).
      const ord1Btn = row('ord-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => ord1Btn.focus());
      await act(async () => {
        fireEvent.keyDown(ord1Btn, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      await stepTime(800);
      const selectsBeforeMidRepeat = calls('clipboard_details_select').length;
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
        await Promise.resolve();
      });
      // Optimistically removed immediately; backend flushes after 95ms batch window.
      expect(document.querySelector('[data-record-id="ord-2"]')).toBeNull();
      await stepTime(100);
      expect(allDeletedIdsSent()).toEqual(['ord-1', 'ord-2']);
      // Before 300ms idle settle, detail pane has NOT synced yet.
      await stepTime(100);
      expect(calls('clipboard_details_select')).toHaveLength(selectsBeforeMidRepeat);
      // After crossing 300ms idle settle (with no keyup), detail pane syncs ONCE to ord-3.
      await stepTime(150);
      expect(calls('clipboard_details_select')).toHaveLength(selectsBeforeMidRepeat + 1);
      expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'ord-3' });

      // 3) Bottom boundary: deleting ord-4 from ord-4 stops without reversing upward to ord-3.
      const ord4Btn = row('ord-4').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => ord4Btn.focus());
      await act(async () => {
        fireEvent.keyDown(ord4Btn, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      await stepTime(300);
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
        await Promise.resolve();
      });
      expect(allDeletedIdsSent()).toEqual(['ord-1', 'ord-2', 'ord-4']);
      expect(row('ord-3')).toBeTruthy();
      expect(document.activeElement).toBe(row('ord-3').querySelector('.history-row-select'));
    } finally {
      vi.useRealTimers();
    }
  });

  it('supports Windows Ctrl+Backspace hold-delete from search focus, preserves query after emptying matches, and rolls back UI/detail cleanly when backend delete fails', async () => {
    const inFlightFail = { release: null as (() => void) | null };
    try {
      bridge.snapshot.capabilities.platform = 'windows';
      bridge.snapshot.capabilities.primaryModifier = 'control';
      bridge.snapshot.capabilities.nativeHistory = false;
      bridge.snapshot.window.clipboardDetailVisible = true;
      bridge.snapshot.window.clipboardDetailId = 'win-1';
      bridge.snapshot.clipboardControls.shortcuts.delete = {
        enabled: true,
        binding: { code: 'Backspace', modifiers: ['control'] },
      };
      records = [
        { id: 'win-1', kind: 'text', text: 'Alpha 1', date: '2026-11-16T11:59:00Z', isFavorite: false, isPinned: false },
        { id: 'win-2', kind: 'text', text: 'Alpha 2', date: '2026-11-16T11:58:00Z', isFavorite: false, isPinned: false },
        { id: 'win-3', kind: 'text', text: 'Alpha 3', date: '2026-11-16T11:57:00Z', isFavorite: false, isPinned: false },
      ];
      let failWin2 = true;
      const originalInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name, args) => {
        if (name === 'clipboard_record_update' && (args as { recordId?: string })?.recordId === 'win-2' && failWin2) {
          await new Promise<void>((resolve) => { inFlightFail.release = resolve; });
          throw new Error('disk_busy');
        }
        return originalInvoke(name, args);
      });

      await mount('clipboard');
      await waitFor(() => expect(row('win-1')).toBeTruthy());
      vi.useFakeTimers();

      const search = screen.getByRole<HTMLInputElement>('searchbox');
      act(() => search.focus());

      // Step 1: deletes win-1 while keeping search focus and syncing detail to win-2.
      await act(async () => {
        fireEvent.keyDown(search, { key: 'Backspace', code: 'Backspace', ctrlKey: true, repeat: false });
        await Promise.resolve();
      });
      await stepTime(10);
      expect(document.activeElement).toBe(search);
      expect(document.querySelector('[data-record-id="win-1"]')).toBeNull();
      expect(row('win-2').hasAttribute('data-keyboard-current')).toBe(true);
      expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'win-2' });

      // Step 2: optimistically delete win-2, release key (flushing win-2 IPC), then win-2 fails ->
      // rollback reloads win-2 into the list, shows error toast, and snaps detail back to surviving win-2!
      await stepTime(100);
      await act(async () => {
        fireEvent.keyDown(search, { key: 'Backspace', code: 'Backspace', ctrlKey: true, repeat: true });
      });
      expect(document.querySelector('[data-record-id="win-2"]')).toBeNull();
      await act(async () => {
        fireEvent.keyUp(window, { key: 'Backspace', code: 'Backspace', ctrlKey: true });
        await Promise.resolve();
      });
      expect(inFlightFail.release).not.toBeNull();

      await act(async () => {
        inFlightFail.release?.();
        inFlightFail.release = null;
        await Promise.resolve();
      });
      await stepTime(10);
      expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-tone')).toBe('error');
      expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'win-2' });
      expect(row('win-2')).toBeTruthy();
      expect(row('win-3')).toBeTruthy();

      // Now allow deletes to succeed and verify trailing repeat on empty list has defaultPrevented (never wipes search input).
      failWin2 = false;
      fireEvent.change(search, { target: { value: 'Alpha' } });
      await stepTime(200);
      await act(async () => {
        fireEvent.keyDown(search, { key: 'Backspace', code: 'Backspace', ctrlKey: true, repeat: false });
        await Promise.resolve();
      });
      await stepTime(100);
      await act(async () => {
        fireEvent.keyDown(search, { key: 'Backspace', code: 'Backspace', ctrlKey: true, repeat: true });
        await Promise.resolve();
      });
      await stepTime(10);
      expect(listRows()).toHaveLength(0);
      const trailingEvent = new KeyboardEvent('keydown', { key: 'Backspace', code: 'Backspace', ctrlKey: true, repeat: true, bubbles: true, cancelable: true });
      act(() => { search.dispatchEvent(trailingEvent); });
      expect(trailingEvent.defaultPrevented).toBe(true);
      expect(search.value).toBe('Alpha');
    } finally {
      inFlightFail.release?.();
      vi.useRealTimers();
    }
  });

  it('prefetches older page on low-water hold-delete without discarding Page 2 when top anchor row is deleted in-place', async () => {
    const page2 = { release: null as (() => void) | null };
    try {
      records = Array.from({ length: 22 }, (_, i) => ({
        id: `ord-${i + 1}`,
        kind: 'text' as const,
        text: `Item ${i + 1}`,
        date: `2026-11-16T10:00:${String(59 - i).padStart(2, '0')}Z`,
        isFavorite: false,
        isPinned: false,
      }));
      let holdPage2Once = true;
      queryHandler = async (request) => {
        const start = request.cursor ? 15 : 0;
        const slice = records.slice(start, start + 15);
        if (request.cursor && holdPage2Once) {
          holdPage2Once = false;
          await new Promise<void>((resolve) => { page2.release = resolve; });
        }
        const firstRow = slice[0];
        const lastRow = slice.at(-1);
        return {
          records: slice,
          firstOrdinaryCursor: firstRow ? { pinned: false, createdAt: 100 - start, sequence: 100 - start } : null,
          lastOrdinaryCursor: lastRow ? { pinned: false, createdAt: 100 - start - slice.length + 1, sequence: 100 - start - slice.length + 1 } : null,
          cursor: start + slice.length < records.length ? { pinned: false, createdAt: 85, sequence: 85 } : null,
          hasMore: start + slice.length < records.length,
          totalRecords: records.length,
        };
      };

      await mount('clipboard');
      await waitFor(() => expect(row('ord-1')).toBeTruthy());
      vi.useFakeTimers();

      // Focus top anchor row ord-1 (14 ordinary items remaining < 15 low-water mark) -> Step 1 triggers loadMore('older') concurrently with delete!
      const btn1 = row('ord-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());
      const queriesBefore = calls('clipboard_query').length;
      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      expect(calls('clipboard_query').length).toBe(queriesBefore + 1);
      expect(calls('clipboard_query').at(-1)?.[1]).toMatchObject({ cursor: { pinned: false, createdAt: 86, sequence: 86 } });

      // Release Page 2 after top anchor ord-1 was already patched out in-place -> Page 2 MUST be merged, NOT discarded!
      await act(async () => {
        page2.release?.();
        page2.release = null;
        await Promise.resolve();
      });
      await stepTime(10);
      expect(document.querySelector('[data-record-id="ord-1"]')).toBeNull();
      expect(row('ord-20')).toBeTruthy();

      // Releasing delete reconciles totalRecords once.
      fireEvent.keyUp(window, { key: 'Meta', code: 'MetaLeft', metaKey: false });
      await stepTime(10);
      expect(document.querySelector('.history-record-count')?.textContent).toBe('21 records');
    } finally {
      page2.release?.();
      vi.useRealTimers();
    }
  });

  it('computes the 3-stage hold-delete acceleration curve accurately across boundaries', () => {
    expect(deleteRepeatStepIntervalMs(1)).toBe(80);
    expect(deleteRepeatStepIntervalMs(4)).toBe(80);
    expect(deleteRepeatStepIntervalMs(5)).toBeLessThan(80);
    expect(deleteRepeatStepIntervalMs(8)).toBeLessThan(deleteRepeatStepIntervalMs(5));
    expect(deleteRepeatStepIntervalMs(12)).toBe(25);
    expect(deleteRepeatStepIntervalMs(50)).toBe(25);
  });

  it('continues deleting onto Page 2 after emptying Page 1 (null survivingId) and stops immediately when loadMore fails', async () => {
    const page2 = { release: null as (() => void) | null };
    try {
      records = Array.from({ length: 6 }, (_, i) => ({
        id: `pg-${i + 1}`,
        kind: 'text' as const,
        text: `Page item ${i + 1}`,
        date: `2026-11-16T10:00:${String(59 - i).padStart(2, '0')}Z`,
        isFavorite: false,
        isPinned: false,
      }));
      let failOlderLoads = false;
      let holdPage2 = true;
      queryHandler = async (request) => {
        if (request.cursor && failOlderLoads) {
          throw new Error('storage_busy');
        }
        const start = request.cursor ? 2 : 0;
        const slice = records.slice(start, start + 2);
        if (request.cursor && holdPage2) {
          holdPage2 = false;
          await new Promise<void>((resolve) => { page2.release = resolve; });
        }
        return {
          records: slice,
          cursor: start + slice.length < records.length ? { pinned: false, createdAt: 100 - start, sequence: 100 - start } : null,
          hasMore: start + slice.length < records.length,
          totalRecords: records.length,
        };
      };

      await mount('clipboard');
      await waitFor(() => expect(row('pg-1')).toBeTruthy());
      vi.useFakeTimers();

      const btn1 = row('pg-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());
      // Step 1 deletes pg-1 (triggers loadMore for Page 2 which stays pending).
      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      // Step 2 deletes pg-2, emptying Page 1 so survivingId becomes null while Page 2 is still pending.
      await stepTime(40);
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });
      expect(listRows()).toHaveLength(0);

      // Keep heartbeat alive while Page 2 is still empty (verifies P1-6 heartbeat not dropped when !record).
      await stepTime(90);
      await act(async () => {
        fireEvent.keyDown(document.body, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });

      // Now Page 2 resolves with pg-3 & pg-4 -> next step MUST delete pg-3 instead of looping loadMore!
      const queriesBeforeResolve = calls('clipboard_query').length;
      await act(async () => {
        page2.release?.();
        page2.release = null;
        await Promise.resolve();
      });
      await stepTime(100);
      expect(document.querySelector('[data-record-id="pg-3"]')).toBeNull();
      await stepTime(100);
      expect(allDeletedIdsSent()).toContain('pg-3');

      // Now simulate older loadMore failure -> loop MUST stop cleanly with zero repeated 30ms IPC retries!
      failOlderLoads = true;
      await act(async () => {
        fireEvent.keyDown(document.body, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });
      await stepTime(90);
      const queriesAfterFirstFailure = calls('clipboard_query').length;
      await stepTime(240);
      expect(calls('clipboard_query').length).toBeLessThanOrEqual(queriesAfterFirstFailure + 1);
      expect(queriesAfterFirstFailure).toBeGreaterThanOrEqual(queriesBeforeResolve);
    } finally {
      page2.release?.();
      vi.useRealTimers();
    }
  });

  it('rolls back multi-item batch + aborted queue failure to the first failed item (selection, detail, and DOM focus), supports last-item rollback, and recovers on subsequent deletes', async () => {
    const batchGate = { release: null as (() => void) | null };
    try {
      bridge.snapshot.window.clipboardDetailVisible = true;
      bridge.snapshot.window.clipboardDetailId = 'rb-1';
      records = [
        { id: 'rb-1', kind: 'text', text: 'One', date: '2026-11-16T11:59:00Z', isFavorite: false, isPinned: false },
        { id: 'rb-2', kind: 'text', text: 'Two', date: '2026-11-16T11:58:00Z', isFavorite: false, isPinned: false },
        { id: 'rb-3', kind: 'text', text: 'Three', date: '2026-11-16T11:57:00Z', isFavorite: false, isPinned: false },
        { id: 'rb-4', kind: 'text', text: 'Four', date: '2026-11-16T11:56:00Z', isFavorite: false, isPinned: false },
      ];
      let failBatchOnce = true;
      let failSingleLastOnce = false;
      const originalInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name, args) => {
        if (name === 'clipboard_records_delete_batch' && failBatchOnce) {
          failBatchOnce = false;
          await new Promise<void>((resolve) => { batchGate.release = resolve; });
          throw new Error('storage_busy');
        }
        if (name === 'clipboard_record_update' && (args as { recordId?: string })?.recordId === 'rb-4' && failSingleLastOnce) {
          failSingleLastOnce = false;
          throw new Error('storage_busy');
        }
        return originalInvoke(name, args);
      });

      await mount('clipboard');
      await waitFor(() => expect(row('rb-1')).toBeTruthy());
      vi.useFakeTimers();

      const btn1 = row('rb-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());

      // Step 1 succeeds on rb-1.
      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      expect(document.querySelector('[data-record-id="rb-1"]')).toBeNull();

      // Queue rb-2 and rb-3 in ONE batch, then release Meta to flush batch (held at batchGate).
      await stepTime(40);
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });
      await stepTime(75);
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });
      await stepTime(10);
      expect(document.querySelector('[data-record-id="rb-2"]')).toBeNull();
      expect(document.querySelector('[data-record-id="rb-3"]')).toBeNull();

      // Release Meta -> flushes [rb-2, rb-3] into ONE batch IPC while detail & focus settle onto surviving rb-4.
      await act(async () => {
        fireEvent.keyUp(window, { key: 'Meta', code: 'MetaLeft', metaKey: false });
        await Promise.resolve();
      });
      expect(batchGate.release).not.toBeNull();
      expect(document.activeElement).toBe(row('rb-4').querySelector('.history-row-select'));

      // Now fail the batch -> MUST roll back selection, detail, AND DOM focus to FIRST failed item rb-2 (NOT rb-3 or rb-4)!
      await act(async () => {
        batchGate.release?.();
        batchGate.release = null;
        await Promise.resolve();
      });
      await stepTime(20);
      expect(row('rb-2')).toBeTruthy();
      expect(row('rb-3')).toBeTruthy();
      expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-tone')).toBe('error');
      expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'rb-2' });
      expect(document.activeElement).toBe(row('rb-2').querySelector('.history-row-select'));

      // Subsequent deletes recover cleanly and delete rb-2 & rb-3!
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      await stepTime(20);
      expect(document.querySelector('[data-record-id="rb-2"]')).toBeNull();
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      await stepTime(20);
      expect(document.querySelector('[data-record-id="rb-3"]')).toBeNull();

      // Now rb-4 is the SOLE remaining item (neighborId === null); failing its delete MUST roll back selection, detail, and focus to rb-4!
      failSingleLastOnce = true;
      await act(async () => {
        fireEvent.keyDown(row('rb-4').querySelector('.history-row-select')!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      await stepTime(20);
      expect(row('rb-4')).toBeTruthy();
      expect(calls('clipboard_details_select').at(-1)?.[1]).toEqual({ recordId: 'rb-4' });
      expect(document.activeElement).toBe(row('rb-4').querySelector('.history-row-select'));
    } finally {
      batchGate.release?.();
      vi.useRealTimers();
    }
  });

  it('reconciles external clipboard_changed arriving during an in-flight single delete and suppresses matching batch echoes', async () => {
    const deleteGate = { release: null as (() => void) | null };
    try {
      records = [
        { id: 'ext-1', kind: 'text', text: 'First', date: '2026-11-16T11:59:00Z', isFavorite: false, isPinned: false },
        { id: 'ext-2', kind: 'text', text: 'Second', date: '2026-11-16T11:58:00Z', isFavorite: false, isPinned: false },
        { id: 'ext-3', kind: 'text', text: 'Third', date: '2026-11-16T11:57:00Z', isFavorite: false, isPinned: false },
      ];
      let holdDeleteOnce = true;
      const originalInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name, args) => {
        if (name === 'clipboard_record_update' && (args as { action?: string })?.action === 'delete' && holdDeleteOnce) {
          holdDeleteOnce = false;
          await new Promise<void>((resolve) => { deleteGate.release = resolve; });
          return originalInvoke(name, args);
        }
        return originalInvoke(name, args);
      });

      await mount('clipboard');
      await waitFor(() => expect(row('ext-1')).toBeTruthy());

      // Start a single delete (deleteBurstActive === false, localWrites === 1).
      const btn1 = row('ext-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());
      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      expect(deleteGate.release).not.toBeNull();

      // While ext-1 delete is still in-flight, an external capture arrives!
      records.unshift({
        id: 'ext-new',
        kind: 'text',
        text: 'Brand new capture',
        date: '2026-11-16T12:00:00Z',
        isFavorite: false,
        isPinned: false,
      });
      await emit('clipboard_changed', { revision: 42, immediate: true });

      // Release ext-1 delete -> settleDeleteBurst MUST NOT drop the external capture as 'local'!
      await act(async () => {
        deleteGate.release?.();
        deleteGate.release = null;
        await Promise.resolve();
      });
      await waitFor(() => expect(row('ext-new')).toBeTruthy());

      // Mixed batch echo containing an unknown external ID MUST trigger a refresh.
      const queriesBeforeMixed = calls('clipboard_query').length;
      records = records.filter((item) => item.id !== 'ext-3');
      await emit('clipboard_changed', { revision: 43, recordIds: ['ext-1', 'ext-3'], deleted: true });
      await waitFor(() => expect(calls('clipboard_query').length).toBeGreaterThan(queriesBeforeMixed));
      expect(document.querySelector('[data-record-id="ext-3"]')).toBeNull();
    } finally {
      deleteGate.release?.();
    }
  });

  it('reloads a failed single delete when the panel was hidden mid-request and reopened before hibernation', async () => {
    const deleteGate = { release: null as (() => void) | null };
    try {
      records = [
        { id: 'hid-1', kind: 'text', text: 'Hidden fail 1', date: '2026-11-16T11:59:00Z', isFavorite: false, isPinned: false },
        { id: 'hid-2', kind: 'text', text: 'Hidden fail 2', date: '2026-11-16T11:58:00Z', isFavorite: false, isPinned: false },
      ];
      const originalInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name, args) => {
        if (name === 'clipboard_record_update' && (args as { recordId?: string })?.recordId === 'hid-1') {
          await new Promise<void>((resolve) => { deleteGate.release = resolve; });
          throw new Error('storage_busy');
        }
        return originalInvoke(name, args);
      });

      await mount('clipboard');
      await waitFor(() => expect(row('hid-1')).toBeTruthy());

      // Delete via context menu (non-repeat path, deferRefill = false), then hide panel before IPC fails.
      fireEvent.contextMenu(row('hid-1'));
      await act(async () => {
        fireEvent.click(screen.getByRole('menuitem', { name: 'Delete' }));
        await Promise.resolve();
      });
      expect(document.querySelector('[data-record-id="hid-1"]')).toBeNull();
      expect(deleteGate.release).not.toBeNull();

      await windowState({ clipboardVisible: false });
      await act(async () => {
        deleteGate.release?.();
        deleteGate.release = null;
        await Promise.resolve();
      });

      // Reopen panel immediately (well before 3s hibernate timer) -> hid-1 MUST reload and reappear!
      await windowState({ clipboardVisible: true });
      await waitFor(() => expect(row('hid-1')).toBeTruthy());
    } finally {
      deleteGate.release?.();
    }
  });

  it('continues hold-delete seamlessly when detail pane is locked (recordsBrowsing=false), refreshes toast across >1.3s holds, and ignores hover mousemove mid-burst', async () => {
    try {
      bridge.snapshot.window.clipboardDetailVisible = true;
      bridge.snapshot.window.clipboardDetailId = 'lk-1';
      bridge.snapshot.window.recordsBrowsing = false;
      records = Array.from({ length: 80 }, (_, i) => ({
        id: `lk-${i + 1}`,
        kind: 'text' as const,
        text: `Locked ${i + 1}`,
        date: `2026-11-16T11:${String(59 - Math.floor(i / 60)).padStart(2, '0')}:${String(59 - (i % 60)).padStart(2, '0')}Z`,
        isFavorite: false,
        isPinned: false,
      }));

      await mount('clipboard');
      await waitFor(() => expect(row('lk-1')).toBeTruthy());
      vi.useFakeTimers();

      const btn1 = row('lk-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());
      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      const initialToast = document.querySelector('.clipboard-feedback-toast');
      expect(initialToast).toBeTruthy();
      const detailSelectsBeforeBurst = calls('clipboard_details_select').length;

      // Hold across >1.35s (past SUCCESS_VISIBLE_MS = 1250ms) with plenty of rows remaining:
      // verifies P1-6 (doesn't stall at item 2 when detailLocked), P2-3 (toast refreshes without
      // unmounting mid-burst), and P2-4 (mousemove ignored mid-burst).
      await stepTime(90);
      for (let tick = 0; tick < 16; tick += 1) {
        await act(async () => {
          fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
        });
        if (tick === 2) {
          const rows = listRows();
          const survivingRow = rows[rows.length - 1];
          if (survivingRow) {
            fireEvent.mouseMove(survivingRow, { clientX: 50, clientY: 120 });
            fireEvent.mouseMove(survivingRow, { clientX: 62, clientY: 132 });
          }
        }
        await stepTime(90);
      }

      // Deleted far more than 2 items even under detailLocked, with zero mid-burst hover detail switches,
      // and the original toast node remained continuously mounted past 1.25s!
      expect(allDeletedIdsSent().length).toBeGreaterThanOrEqual(20);
      expect(calls('clipboard_details_select')).toHaveLength(detailSelectsBeforeBurst);
      expect(document.querySelector('.clipboard-feedback-toast')).toBe(initialToast);
      expect(initialToast?.hasAttribute('data-exiting')).toBe(false);

      fireEvent.keyUp(window, { key: 'Meta', code: 'MetaLeft', metaKey: false });
      await stepTime(10);
    } finally {
      vi.useRealTimers();
    }
  });

  it('flushes queued batch deletes immediately on panel hide and chunks >24 queued deletes into bounded batches', async () => {
    try {
      records = Array.from({ length: 35 }, (_, i) => ({
        id: `fl-${i + 1}`,
        kind: 'text' as const,
        text: `Flush ${i + 1}`,
        date: `2026-11-16T11:59:${String(59 - i).padStart(2, '0')}Z`,
        isFavorite: false,
        isPinned: false,
      }));

      await mount('clipboard');
      await waitFor(() => expect(row('fl-1')).toBeTruthy());
      vi.useFakeTimers();

      const btn1 = row('fl-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());
      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      // Queue fl-2 inside the 80ms batch window, then hide panel after only 20ms -> MUST flush immediately!
      await stepTime(20);
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });
      expect(allDeletedIdsSent()).toEqual(['fl-1']);
      await windowState({ clipboardVisible: false });
      expect(allDeletedIdsSent()).toEqual(['fl-1', 'fl-2']);

      // Reopen panel and verify direct batch chunking caps each IPC batch at 24 IDs (avoid waitFor under fake timers).
      await windowState({ clipboardVisible: true });
      await stepTime(10);
      expect(row('fl-3')).toBeTruthy();
      const hook = renderHook(() => useClipboard(true, '', null, undefined, null, '', true));
      await act(async () => { await Promise.resolve(); });
      const batchCallsBefore = calls('clipboard_records_delete_batch').length;
      const queuedPromises: Promise<boolean>[] = [];
      act(() => {
        for (let i = 3; i <= 30; i += 1) {
          queuedPromises.push(hook.result.current.update(`fl-${i}`, 'delete', undefined, { batch: true }));
        }
      });
      await stepTime(120);
      await act(async () => { await Promise.all(queuedPromises); });
      const newBatches = calls('clipboard_records_delete_batch').slice(batchCallsBefore);
      expect(newBatches.length).toBeGreaterThanOrEqual(2);
      for (const [, args] of newBatches) {
        expect((args as { recordIds: string[] }).recordIds.length).toBeLessThanOrEqual(24);
      }
      // Verify unmount also flushes a queued batch delete immediately before the 95ms timer expires.
      act(() => {
        void hook.result.current.update('fl-31', 'delete', undefined, { batch: true });
      });
      expect(allDeletedIdsSent()).not.toContain('fl-31');
      await act(async () => {
        hook.unmount();
        await Promise.resolve();
      });
      expect(allDeletedIdsSent()).toContain('fl-31');
    } finally {
      vi.useRealTimers();
    }
  });

  it('reconciles a tombstone-emptied filtered page (hasMore=true) once an in-flight hold-delete batch completes', async () => {
    const deleteGate = { release: null as (() => void) | null };
    try {
      records = [
        { id: 'cat-1', kind: 'text', text: 'Alpha 1', date: '2026-11-16T11:59:00Z', isFavorite: false, isPinned: false },
        { id: 'cat-2', kind: 'text', text: 'Alpha 2', date: '2026-11-16T11:58:00Z', isFavorite: false, isPinned: false },
        { id: 'cat-3', kind: 'text', text: 'Alpha 3', date: '2026-11-16T11:57:00Z', isFavorite: false, isPinned: false },
      ];
      // Return only 2 records per page so filtering out cat-1 & cat-2 leaves an empty page with hasMore=true!
      queryHandler = async (request) => {
        const filtered = records.filter((r) => (!request.kind || matchesKindFilter(r, request.kind)));
        const slice = filtered.slice(0, 2);
        return {
          records: slice,
          cursor: filtered.length > 2 ? { pinned: false, createdAt: 1, sequence: 1 } : null,
          hasMore: filtered.length > 2,
          totalRecords: filtered.length,
        };
      };
      const originalInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name, args) => {
        if (name === 'clipboard_record_update' && (args as { recordId?: string })?.recordId === 'cat-2') {
          await new Promise<void>((resolve) => { deleteGate.release = resolve; });
          return originalInvoke(name, args);
        }
        return originalInvoke(name, args);
      });

      await mount('clipboard');
      await waitFor(() => expect(row('cat-1')).toBeTruthy());
      vi.useFakeTimers();

      const btn1 = row('cat-1').querySelector<HTMLButtonElement>('.history-row-select')!;
      act(() => btn1.focus());
      // Delete cat-1, then hold-delete cat-2 (cat-2 stays queued in-flight).
      await act(async () => {
        fireEvent.keyDown(btn1, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: false });
        await Promise.resolve();
      });
      await stepTime(40);
      await act(async () => {
        fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace', metaKey: true, repeat: true });
      });

      // Switch to Text category BEFORE cat-2 finishes -> flushes cat-2 (held at deleteGate);
      // DB still returns [cat-2, cat-3] or tombstone-filtered page, and once cat-2 settles, list MUST reconcile to show cat-3!
      selectFooterFilter('text');
      await stepTime(10);
      expect(deleteGate.release).not.toBeNull();
      await act(async () => {
        deleteGate.release?.();
        deleteGate.release = null;
        await Promise.resolve();
      });
      await stepTime(20);
      expect(row('cat-3')).toBeTruthy();
      expect(document.querySelector('[data-record-id="cat-2"]')).toBeNull();
    } finally {
      deleteGate.release?.();
      vi.useRealTimers();
    }
  });
});

describe('cold-open readiness and list image loading stability', () => {
  it('signals clipboard_ready once after initial records load and also on initial query error', async () => {
    const view = await mount('clipboard');
    await act(async () => { flushFrames(); });
    await waitFor(() => expect(calls('clipboard_ready')).toHaveLength(1));
    await act(async () => {
      emit('clipboard_changed', { revision: 2 });
    });
    await waitFor(() => expect(calls('clipboard_query').length).toBeGreaterThanOrEqual(2));
    await act(async () => { flushFrames(); });
    expect(calls('clipboard_ready')).toHaveLength(1);
    view.unmount();

    queryHandler = async () => { throw new Error('load'); };
    bridge.invoke.mockClear();
    await mount('clipboard');
    await act(async () => { flushFrames(); });
    await waitFor(() => expect(calls('clipboard_ready')).toHaveLength(1));
  });

  it('marks list image previews as data-list-loading until loaded or failed and enforces real CSS min-height', async () => {
    records = [{
      id: 'img-cold-1',
      kind: 'image',
      text: '',
      date: '2026-12-20T00:00:00Z',
      isFavorite: false,
      isPinned: false,
      sourceApp: null,
      imagePath: '/tmp/cold.png',
    }];
    const { container } = await mount('clipboard');
    await waitFor(() => expect(container.querySelector('.clipboard-image-preview')).not.toBeNull());
    const preview = container.querySelector<HTMLElement>('.clipboard-image-preview')!;
    expect(preview.getAttribute('data-list-loading')).toBe('true');

    await waitFor(() => expect(preview.querySelector('img')).not.toBeNull());
    const img = preview.querySelector('img')!;
    expect(preview.getAttribute('data-list-loading')).toBe('true');
    fireEvent.load(img);
    expect(preview.getAttribute('data-list-loading')).toBeNull();

    // Error state also removes data-list-loading so fallback renders cleanly.
    fireEvent.error(img);
    await waitFor(() => expect(preview.getAttribute('data-list-loading')).toBeNull());
    expect(preview.querySelector('[role="img"]')).not.toBeNull();

    // Real CSS cascade check for pre-snapshot fallback surface and list image loading min-height.
    const style = document.createElement('style');
    style.textContent = `${readFileSync('src/styles.css', 'utf8')}\n${readFileSync('src/clipboard/clipboard.css', 'utf8')}`;
    document.head.appendChild(style);
    const prevNative = document.documentElement.dataset.native;
    const prevMaterial = document.documentElement.dataset.nativeMaterial;
    const surface = document.createElement('main');
    surface.className = 'app-surface clipboard';
    const panel = document.createElement('section');
    panel.className = 'history-panel clipboard-panel';
    panel.style.setProperty('--clipboard-image-height', '80px');
    const listLoading = document.createElement('span');
    listLoading.className = 'clipboard-image-preview';
    listLoading.setAttribute('data-list-loading', 'true');
    const defaultPanel = document.createElement('section');
    defaultPanel.className = 'history-panel clipboard-panel';
    const defaultLoading = document.createElement('span');
    defaultLoading.className = 'clipboard-image-preview';
    defaultLoading.setAttribute('data-list-loading', 'true');
    const detailPanel = document.createElement('section');
    detailPanel.className = 'history-panel clipboard-detail';
    const detailPreview = document.createElement('span');
    detailPreview.className = 'clipboard-image-preview';
    detailPreview.setAttribute('data-list-loading', 'true');
    panel.appendChild(listLoading);
    defaultPanel.appendChild(defaultLoading);
    detailPanel.appendChild(detailPreview);
    document.body.append(surface, panel, defaultPanel, detailPanel);
    try {
      document.documentElement.dataset.native = 'true';
      delete document.documentElement.dataset.nativeMaterial;
      expect(getComputedStyle(surface).backgroundColor).toMatch(/^(transparent|rgba\(0, 0, 0, 0\))$/);
      expect(getComputedStyle(surface).boxShadow).toBe('none');

      document.documentElement.dataset.nativeMaterial = 'false';
      expect(getComputedStyle(surface).boxShadow).not.toBe('none');

      document.documentElement.dataset.nativeMaterial = 'true';
      expect(getComputedStyle(surface).backgroundColor).toMatch(/^(transparent|rgba\(0, 0, 0, 0\))$/);
      expect(getComputedStyle(surface).boxShadow).toBe('none');

      expect(getComputedStyle(listLoading).minHeight).toBe('80px');
      expect(getComputedStyle(defaultLoading).minHeight).toBe('64px');
      expect(getComputedStyle(detailPreview).minHeight).not.toBe('64px');
      expect(getComputedStyle(detailPreview).minHeight).not.toBe('80px');
    } finally {
      if (prevNative === undefined) delete document.documentElement.dataset.native;
      else document.documentElement.dataset.native = prevNative;
      if (prevMaterial === undefined) delete document.documentElement.dataset.nativeMaterial;
      else document.documentElement.dataset.nativeMaterial = prevMaterial;
      surface.remove();
      panel.remove();
      defaultPanel.remove();
      detailPanel.remove();
      style.remove();
    }
  });
});

describe('list favicon lifecycle', () => {
  const url = 'https://docs.example.org/page';
  const faviconCommand = 'clipboard_link_favicons_prefetch';
  const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
  afterEach(() => vi.useRealTimers());

  it('prefetches ordinary search and tracking links while withholding sensitive and incomplete URLs', async () => {
    vi.useFakeTimers();
    const texts = [
      'https://search.example.org/?q=docs&utm_source=mail',
      'https://private.example.org/?q=docs&X-Amz-Credential=example',
      'https://encoded.example.org/?%61ccess%5ftoken=example',
      'https://nested.example.org/?account%5BclientSecret%5D=example',
      `https://truncated.example.org/?q=${'x'.repeat(256)}&token=example`.slice(0, 256),
      `https://path.example.org/${'x'.repeat(256)}?token=example`.slice(0, 256),
    ];
    render(<>
      {texts.map((text) => <ClipboardTextPreview key={text} text={text} layout="list" className="history-preview" textSubtype="link" native />)}
      <ClipboardNotePreview record={{ id: 'note', kind: 'text', text: 'https://noted.example.org/?session_id=example', date: '', title: 'Note', isFavorite: false, isPinned: false }} revealed={false} native />
      <ClipboardTextPreview text="https://hidden.example.org/?q=docs" layout="list" className="history-preview" native active={false} />
      <ClipboardTextPreview text="https://disabled.example.org/?q=docs" layout="list" className="history-preview" native linkPreviewEnabled={false} />
    </>);
    await advance(50);
    expect(calls(faviconCommand).map(([, args]) => args)).toEqual([{ hosts: ['search.example.org'] }]);
  });

  it('unqueues favicons when rows leave the viewport before dispatch', async () => {
    vi.useFakeTimers();
    let intersect!: (visible: boolean) => void;
    class Observer {
      constructor(private readonly callback: IntersectionObserverCallback) {}
      observe(target: Element) {
        intersect = (isIntersecting) => this.callback(
          [{ target, isIntersecting } as IntersectionObserverEntry], this as unknown as IntersectionObserver,
        );
      }
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('IntersectionObserver', Observer);
    try {
      render(<ClipboardTextPreview text={url} layout="list" className="history-preview" native />);
      await advance(50);
      expect(calls(faviconCommand)).toHaveLength(0);
      act(() => intersect(true));
      act(() => intersect(false));
      await advance(50);
      expect(calls(faviconCommand)).toHaveLength(0);
      act(() => intersect(true));
      await advance(50);
      expect(calls(faviconCommand)).toHaveLength(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('reuses a ready icon for fourteen days before checking it again', async () => {
    vi.useFakeTimers();
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => name === faviconCommand
      ? { ready: ['docs.example.org'], missing: [] } : original(name, args));
    const row = (active: boolean) => <ClipboardTextPreview text={url} layout="list" className="history-preview" native active={active} />;
    const { rerender } = render(row(true));
    await advance(50);
    expect(calls(faviconCommand)).toHaveLength(1);
    rerender(row(false));
    await advance(13 * 24 * 60 * 60_000);
    rerender(row(true));
    await advance(50);
    expect(calls(faviconCommand)).toHaveLength(1);
    rerender(row(false));
    await advance(24 * 60 * 60_000);
    rerender(row(true));
    await advance(50);
    expect(calls(faviconCommand)).toHaveLength(2);
  });

  it('honors the remaining disk lifetime instead of restarting the fourteen-day clock', async () => {
    vi.useFakeTimers();
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => name === faviconCommand
      ? { ready: ['docs.example.org'], missing: [], ttlSecs: { 'docs.example.org': 60 } } : original(name, args));
    const row = (active: boolean) => <ClipboardTextPreview text={url} layout="list" className="history-preview" native active={active} />;
    const { rerender } = render(row(true));
    await advance(50);
    expect(calls(faviconCommand)).toHaveLength(1);
    rerender(row(false));
    await advance(60_000);
    rerender(row(true));
    await advance(50);
    expect(calls(faviconCommand)).toHaveLength(2);
  });

  it('limits favicon batches and recovers when the backend drops a queued host', async () => {
    vi.useFakeTimers();
    const urls = Array.from({ length: 26 }, (_, index) => `https://host-${index}.example.org/path`);
    render(<>{urls.map((text) => <ClipboardTextPreview key={text} text={text} layout="list" className="history-preview" native />)}</>);
    await advance(50);
    const batches = () => calls(faviconCommand).map(([, args]) => (args as { hosts: string[] }).hosts);
    expect(batches()).toHaveLength(1);
    expect(batches()[0]).toHaveLength(24);
    await advance(100_000);
    expect(batches().length).toBeGreaterThan(1);
    expect(batches().every((hosts) => hosts.length <= 24)).toBe(true);
    expect(batches().slice(1).flat()).toContain('host-0.example.org');
    expect(batches().slice(1).flat()).toContain('host-25.example.org');
  });

  it('ignores a late favicon IPC result after a newer event and recovers an errored asset with a new URL', async () => {
    vi.useFakeTimers();
    const original = bridge.invoke.getMockImplementation()!;
    let finish!: (result: unknown) => void;
    bridge.invoke.mockImplementation(async (name, args) => name === faviconCommand
      ? new Promise((resolve) => { finish = resolve; })
      : original(name, args));
    const host = 'docs.example.org';
    const { container } = render(<ClipboardTextPreview text={url} layout="list" className="history-preview" native />);
    const icon = () => container.querySelector<HTMLImageElement>('img.clipboard-favicon-img');
    await advance(50);
    act(() => applyFaviconUpdate(host, true));
    const firstSrc = icon()?.getAttribute('src');
    expect(firstSrc).toBeTruthy();
    await act(async () => finish({ ready: [], missing: [host] }));
    expect(icon()?.getAttribute('src')).toBe(firstSrc);
    fireEvent.error(icon()!);
    expect(icon()).toBeNull();
    act(() => applyFaviconUpdate(host, true, true));
    expect(icon()?.getAttribute('src')).toContain('?v=');
    expect(icon()?.getAttribute('src')).not.toBe(firstSrc);
    act(() => resetFaviconSessionCache(true));
    act(() => applyFaviconUpdate(host, true, true));
    expect(icon()).toBeNull();
  });

  it('preserves colored tag icon color on toolbar hover/expanded and gives editor error action buttons a valid foreground color (real CSS)', () => {
    const style = document.createElement('style');
    style.textContent = `${readFileSync('src/styles.css', 'utf8')}\n${readFileSync('src/clipboard/clipboard.css', 'utf8')}`;
    document.head.appendChild(style);
    const panel = document.createElement('section');
    panel.className = 'history-panel';
    panel.innerHTML = `
      <header class="history-toolbar">
        <button type="button" class="icon-button history-filter-trigger record-favorite" aria-expanded="true" data-hovered="true" style="--action-bookmark-color: rgb(255, 100, 0);"></button>
      </header>
      <p class="clipboard-editor-error" style="--foreground: 0 0% 10%; --destructive-text: 0 70% 45%;">Error <button type="button">Retry</button></p>
    `;
    document.body.appendChild(panel);
    try {
      const tagBtn = panel.querySelector<HTMLButtonElement>('.history-filter-trigger.record-favorite')!;
      expect(getComputedStyle(tagBtn).color).toBe('rgb(255, 100, 0)');
      const retryBtn = panel.querySelector<HTMLButtonElement>('.clipboard-editor-error button')!;
      const retryColor = getComputedStyle(retryBtn).color;
      expect(retryColor).toBe('rgb(26, 26, 26)');
      expect(retryColor).not.toContain('destructive');
    } finally {
      panel.remove();
      style.remove();
    }
  });
});
