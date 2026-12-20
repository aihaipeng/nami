// @vitest-environment jsdom
// @ts-expect-error Vitest runs in Node; the app's TypeScript configuration includes browser types only.
import { readFileSync } from 'node:fs';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import userEvent from '@testing-library/user-event';
import { bridge, calls, emit, flushFrames, mount, windowState } from './harness';
import { createRef, useRef, useState } from 'react';
import { HistoryList, type HistoryListHandle } from '../../src/shared/HistoryList';
import { DEFAULT_ROW_HEIGHT } from '../../src/shared/virtualList';
import { FloatingPanel } from '../../src/shared/FloatingPanel';
import { ActivityBeam } from '../../src/shared/ActivityBeam';
import { RecordActions } from '../../src/shared/RecordActions';
import { ClipboardMenu } from '../../src/clipboard/ClipboardMenu';
import { translator } from '../../src/shared/i18n';

const clipboardRecords: Array<{
  id: string;
  kind: string;
  title: string;
  text: string;
  date: string;
  isFavorite: boolean;
  bookmarkId?: string | null;
  isPinned: boolean;
  sourceAppId: number | null;
}> = [
  { id: 'clip-first', kind: 'text', title: '', text: 'Saved text', date: '2026-11-15T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, sourceAppId: null },
  { id: 'clip-favorite', kind: 'text', title: '', text: 'Favorite text', date: '2026-11-15T11:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false, sourceAppId: null },
];
let savedText = 'Saved text';
let failSave = false;

beforeEach(() => {
  savedText = 'Saved text'; failSave = false;
  bridge.snapshot.bookmarkGroups = [
    { id: 'bm-1', name: 'Tag 1', color: 'amber', position: 0, createdAt: 1 },
  ];
  bridge.snapshot.capabilities.nativeHistory = false;
  bridge.snapshot.capabilities.nativeChrome = false;
  bridge.snapshot.window.standaloneTranslationVisible = false;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = false;
  bridge.snapshot.window.clipboardDetailTranslate = false;
  bridge.snapshot.window.clipboardExtent = bridge.snapshot.window.clipboardWidth;
  bridge.snapshot.window.rightExtent = 0;
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_query') {
      const { query, favoritesOnly, bookmarkId } = args as { query: string; favoritesOnly: boolean; bookmarkId?: string };
      const page = (favorites: boolean) => {
        const records = clipboardRecords.filter((record) => (!favorites || record.bookmarkId === 'bm-1' || record.isFavorite) && record.text.toLowerCase().includes(query.toLowerCase()));
        return { records, sources: {}, totalRecords: records.length, hasMore: false, cursor: null };
      };
      const onlyBookmark = Boolean(favoritesOnly || bookmarkId);
      return { page: page(onlyBookmark), alternate: page(!onlyBookmark) };
    }
    if (name === 'clipboard_record_detail') {
      const id = (args as { recordId?: string })?.recordId ?? 'clip-first';
      const found = clipboardRecords.find((record) => record.id === id);
      const text = id === 'clip-first' ? savedText : (found?.text ?? savedText);
      return {
        id,
        title: found?.title ?? '',
        text,
        kind: found?.kind ?? 'text',
        date: found?.date ?? '2026-11-15T12:00:00Z',
        isFavorite: found?.isFavorite ?? false,
        isPinned: found?.isPinned ?? false,
        sourceApp: null,
        width: null,
        height: null,
        size: null,
        characterCount: text.length,
        files: [],
      };
    }
    if (name === 'clipboard_record_copy') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_record_update') { if (failSave) throw new Error('save_failed'); savedText = (args as { text: string }).text; }
    return original(name, args);
  });
});

const panel = () => document.querySelector<HTMLElement>('.clipboard-panel')!;
const search = () => within(panel()).getByRole('searchbox', { hidden: true }) as HTMLInputElement;

describe('unified records workspace', () => {
  it('pins, toggles shortcut help, and focuses search in the clipboard view', async () => {
    await mount('clipboard');
    const toolbar = within(panel().querySelector<HTMLElement>('.history-toolbar')!);
    const help = () => within(panel()).queryByRole('dialog', { name: 'Shortcuts' });
    const key = (code: string, key: string, shiftKey = false, repeat = false, altKey = false) => fireEvent.keyDown(document.activeElement!, { code, key, metaKey: true, altKey, shiftKey, repeat });
    toolbar.getByRole('button', { name: 'Pin window' }).focus();
    key('KeyP', 'P', false, false, true);
    expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'clipboard', pinned: true });
    await windowState({ clipboardPinned: true });
    key('KeyP', 'P', false, false, true);
    expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'clipboard', pinned: false });
    await windowState({ clipboardPinned: false });
    key('KeyK', 'k');
    expect(help()?.textContent).toContain('Focus Search');
    expect(screen.getAllByRole('dialog', { name: 'Shortcuts' })).toHaveLength(1);
    key('KeyK', 'k', false, true);
    expect(help()).toBeTruthy();
    key('KeyK', 'k');
    expect(help()).toBeNull();
    key('KeyK', 'k');
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(help()).toBeNull();
    expect(calls('window_hide')).toHaveLength(0);
    key('KeyF', 'f');
    expect(document.activeElement).toBe(search());
  });

  it('honors modified direction and close keys after remapping a shared shortcut', async () => {
    const preferences = bridge.snapshot.translationPreferences;
    preferences.shortcuts.focusSearch = { code: 'ArrowDown', modifiers: ['meta'] };
    preferences.shortcuts.showShortcuts = { code: 'KeyW', modifiers: ['shift', 'meta'] };
    await mount('clipboard');
    const row = panel().querySelector<HTMLButtonElement>('.history-row-select')!;
    row.focus();
    fireEvent.keyDown(row, { key: 'ArrowDown', code: 'ArrowDown', metaKey: true });
    expect(document.activeElement).toBe(search());
    fireEvent.keyDown(search(), { key: 'W', code: 'KeyW', metaKey: true, shiftKey: true });
    expect(within(panel()).getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    expect(calls('window_hide')).toHaveLength(0);
  });

  it('uses saved shared bindings and ignores disabled or composing shortcuts', async () => {
    const preferences = bridge.snapshot.translationPreferences;
    preferences.shortcuts.focusSearch = { code: 'KeyJ', modifiers: ['alt'] };
    preferences.disabledShortcuts = ['showShortcuts'];
    await mount('clipboard');
    const button = within(panel()).getByRole('button', { name: 'Shortcuts' });
    button.focus();
    fireEvent.keyDown(button, { key: 'k', code: 'KeyK', metaKey: true });
    expect(button.getAttribute('aria-expanded')).toBe('false');
    fireEvent.keyDown(button, { key: 'f', code: 'KeyF', metaKey: true });
    fireEvent.keyDown(button, { key: 'j', code: 'KeyJ', altKey: true, isComposing: true });
    expect(document.activeElement).toBe(button);
    fireEvent.keyDown(button, { key: 'j', code: 'KeyJ', altKey: true });
    expect(document.activeElement).toBe(search());
  });

  it('deletes the targeted clipboard record on the first menu click', async () => {
    await mount('clipboard');
    const target = panel().querySelector('[data-record-id="clip-first"]')!;
    fireEvent.contextMenu(target);
    fireEvent.click(screen.getByRole('menuitem', { name: 'Delete' }));
    await waitFor(() => expect(calls('clipboard_record_update')).toHaveLength(1));
    expect(calls('clipboard_record_update')[0][1]).toEqual({ recordId: 'clip-first', action: 'delete' });
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it.each(['{Enter}', ' '])('deletes on the first button activation with %s', async (key) => {
    const onUpdate = vi.fn();
    const user = userEvent.setup();
    render(<RecordActions t={translator('en')} native favorite={false} pinned={false} deleteLabel="Delete" onUpdate={onUpdate} />);
    screen.getByRole('button', { name: 'Delete' }).focus();
    await user.keyboard(key);
    expect(onUpdate).toHaveBeenCalledExactlyOnceWith('delete');
  });

  it('keeps one favorite icon element and switches between outline and filled states with color', () => {
    const props = { t: translator('en'), native: true, pinned: false, deleteLabel: 'Delete', onUpdate: vi.fn(), onNote: vi.fn() };
    const view = render(<RecordActions {...props} favorite={false} noted={false} />);
    const icon = screen.getByRole('button', { name: 'Tag' }).firstElementChild;
    expect(icon?.getAttribute('data-symbol')).toBe('bookmark');
    expect(screen.getByRole('button', { name: 'Note' }).classList.contains('record-noted')).toBe(false);
    view.rerender(<RecordActions {...props} favorite noted />);
    const favorite = screen.getByRole('button', { name: 'Tag', pressed: true });
    expect(favorite.firstElementChild).toBe(icon);
    expect(favorite.classList.contains('record-favorite')).toBe(true);
    expect(icon?.getAttribute('data-symbol')).toBe('bookmark.fill');
    expect(screen.getByRole('button', { name: 'Note' }).classList.contains('record-noted')).toBe(true);
    view.rerender(<RecordActions {...props} favorite={false} noted={false} />);
    expect(screen.getByRole('button', { name: 'Tag' }).firstElementChild).toBe(icon);
    expect(screen.getByRole('button', { name: 'Tag' }).classList.contains('record-favorite')).toBe(false);
    expect(icon?.getAttribute('data-symbol')).toBe('bookmark');
    expect(screen.getByRole('button', { name: 'Note' }).classList.contains('record-noted')).toBe(false);
  });

  function filterTrigger(root: HTMLElement = panel()) {
    return root.querySelector<HTMLButtonElement>('.history-filter-trigger')!;
  }
  function selectFilter(id: string, root: HTMLElement = panel()) {
    fireEvent.click(filterTrigger(root));
    const option = document.querySelector<HTMLButtonElement>(`.history-filter-popover [data-filter-option="${id}"]`)!;
    fireEvent.click(option);
  }

  it('uses the filled favorite icon and active color in the clipboard footer and menu', async () => {
    await mount('clipboard');
    const pane = panel();
    const trigger = filterTrigger(pane);
    selectFilter('bookmark:bm-1', pane);
    expect(trigger.dataset.filter).toBe('bookmark:bm-1');
    expect(trigger.classList.contains('record-favorite')).toBe(true);
    expect(trigger.querySelector('[data-symbol="bookmark.fill"]')).toBeTruthy();
    const row = await waitFor(() => {
      const element = pane.querySelector<HTMLElement>('[data-record-id="clip-favorite"]');
      expect(element).toBeTruthy(); return element!;
    });
    fireEvent.contextMenu(row);
    const favorite = screen.getByRole('menuitem', { name: 'Remove tag' });
    expect(favorite.querySelector('[data-symbol="bookmark.fill"]')).toBeTruthy();
    expect(favorite.classList.contains('record-favorite')).toBe(true);
    expect(screen.getByRole('menuitem', { name: 'Note' }).classList.contains('record-noted')).toBe(false);
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    selectFilter('all', pane);
    expect(trigger.dataset.filter).toBe('all');
    expect(trigger.classList.contains('record-favorite')).toBe(false);

    const menuView = render(
      <ClipboardMenu
        record={{ ...clipboardRecords[0], kind: 'text', title: 'Has note' }}
        snapshot={bridge.snapshot}
        x={0}
        y={0}
        canPaste
        canTranslate={false}
        canOpenTarget={false}
        t={translator('en')}
        onClose={vi.fn()}
        onReturnFocus={vi.fn()}
        onAction={vi.fn()}
      />,
    );
    const noteItem = screen.getByRole('menuitem', { name: 'Note' });
    expect(noteItem.querySelector('[data-symbol="note"]')).toBeTruthy();
    expect(noteItem.classList.contains('record-noted')).toBe(true);
    menuView.unmount();
  });

  it.each([{ favorite: true, pinned: false }, { favorite: false, pinned: true }])('keeps a protected detail delete in place but disabled: %j', (marks) => {
    const update = vi.fn();
    render(<RecordActions t={translator('en')} native {...marks} deleteLabel="Delete" onUpdate={update} retainDelete />);
    const button = screen.getByRole('button', { name: 'Delete' });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(button);
    expect(update).not.toHaveBeenCalled();
  });

  it('blocks conflicting deletion during processing while keeping independent actions available', () => {
    render(<RecordActions t={translator('en')} native favorite={false} pinned={false} deleteLabel="Delete" onUpdate={vi.fn()} onNote={vi.fn()} onTranslate={vi.fn()} busy />);
    for (const label of ['Delete', 'Translate']) expect((screen.getByRole('button', { name: label }) as HTMLButtonElement).disabled).toBe(true);
    for (const label of ['Note', 'Tag', 'Pin']) expect((screen.getByRole('button', { name: label }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('suppresses very short activity without mounting glow layers and cancels its delayed reveal', () => {
    vi.useFakeTimers();
    try {
      const view = render(<ActivityBeam label="Working" active />);
      const track = view.container.firstElementChild!;
      expect(track.getAttribute('data-visible')).toBe('false');
      expect(track.querySelectorAll('.activity-beam-glow')).toHaveLength(0);
      act(() => vi.advanceTimersByTime(250));
      view.rerender(<ActivityBeam label="Working" active={false} />);
      act(() => vi.advanceTimersByTime(800));
      expect(view.container.querySelector('.activity-beam')).toBeNull();
      expect(screen.queryByRole('progressbar')).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
    } finally { vi.useRealTimers(); }
  });

  it('reveals 6-layer sweep glow after 300ms, preserves nodes for 700ms fade-out, and unmounts track and layers when idle', () => {
    vi.useFakeTimers();
    try {
      const view = render(<ActivityBeam label="Working" active />);
      const track = view.container.firstElementChild!;
      act(() => vi.advanceTimersByTime(299));
      expect(track.getAttribute('data-visible')).toBe('false');
      expect(track.querySelector('.activity-beam-sweep')).toBeNull();
      act(() => vi.advanceTimersByTime(1));
      expect(track.getAttribute('data-visible')).toBe('true');
      expect(track.getAttribute('style')).toBeNull();
      expect(track.querySelectorAll('.activity-beam-sweep')).toHaveLength(1);
      expect(track.querySelectorAll('.activity-beam-glow')).toHaveLength(6);

      view.rerender(<ActivityBeam label="Working" active={false} />);
      expect(view.container.firstElementChild).toBe(track);
      expect(track.getAttribute('data-visible')).toBe('false');
      expect(track.getAttribute('aria-hidden')).toBe('true');
      expect(screen.queryByRole('progressbar')).toBeNull();
      // Layers stay mounted during the 700ms fade-out window, then unmount cleanly.
      expect(track.querySelectorAll('.activity-beam-glow')).toHaveLength(6);
      act(() => vi.advanceTimersByTime(750));
      expect(view.container.querySelector('.activity-beam')).toBeNull();
      expect(vi.getTimerCount()).toBe(0);

      // Re-entering active mid-fade-out and cancelling still guarantees track & layer cleanup.
      view.rerender(<ActivityBeam label="Working" active />);
      act(() => vi.advanceTimersByTime(300));
      expect(view.container.firstElementChild?.getAttribute('data-visible')).toBe('true');
      view.rerender(<ActivityBeam label="Working" active={false} />);
      act(() => vi.advanceTimersByTime(200));
      view.rerender(<ActivityBeam label="Working" active />);
      act(() => vi.advanceTimersByTime(100));
      view.rerender(<ActivityBeam label="Working" active={false} />);
      act(() => vi.advanceTimersByTime(750));
      expect(view.container.querySelector('.activity-beam')).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
    } finally { vi.useRealTimers(); }
  });

  it('supports delay=0 immediate reveal on mounted instances and unmounts immediately under reduced motion', () => {
    vi.useFakeTimers();
    const originalMatchMedia = window.matchMedia;
    let reduced = false;
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query === '(prefers-reduced-motion: reduce)' ? reduced : false,
      media: query,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }));
    try {
      const view = render(<ActivityBeam label="Working" active={false} delay={0} />);
      expect(view.container.firstElementChild).toBeNull();
      view.rerender(<ActivityBeam label="Working" active delay={0} />);
      const track = view.container.firstElementChild!;
      expect(track).not.toBeNull();
      expect(track.getAttribute('data-visible')).toBe('true');
      expect(track.querySelectorAll('.activity-beam-glow')).toHaveLength(6);

      // transitionend unmounts track & layers early and clears the fallback cleanup timer.
      view.rerender(<ActivityBeam label="Working" active={false} delay={0} />);
      const transition = new Event('transitionend', { bubbles: true });
      Object.defineProperty(transition, 'propertyName', { value: 'opacity' });
      fireEvent(track, transition);
      expect(view.container.querySelector('.activity-beam')).toBeNull();
      expect(vi.getTimerCount()).toBe(0);

      // Under reduced motion, stopping unmounts immediately without waiting for fade-out.
      reduced = true;
      view.rerender(<ActivityBeam label="Working" active delay={0} />);
      expect(view.container.firstElementChild?.getAttribute('data-visible')).toBe('true');
      view.rerender(<ActivityBeam label="Working" active={false} delay={0} />);
      expect(view.container.querySelector('.activity-beam')).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.stubGlobal('matchMedia', originalMatchMedia);
      vi.useRealTimers();
    }
  });

  it('cleans up the reveal timer when its media placeholder unmounts', () => {
    vi.useFakeTimers();
    try {
      const view = render(<ActivityBeam label="Working" />);
      expect(vi.getTimerCount()).toBe(1);
      view.unmount();
      expect(vi.getTimerCount()).toBe(0);
    } finally { vi.useRealTimers(); }
  });

  it('keeps a protected delete button for its exit animation, blocks it immediately and can reverse the exit', () => {
    const onUpdate = vi.fn();
    const props = { t: translator('en'), native: true, pinned: false, deleteLabel: 'Delete', onUpdate };
    const view = render(<RecordActions {...props} favorite={false} />);
    expect(view.container.querySelector('[data-action=pin]')?.getAttribute('style') ?? '').not.toMatch(/translate/i);
    const button = screen.getByRole('button', { name: 'Delete' }) as HTMLButtonElement;
    view.rerender(<RecordActions {...props} favorite />);
    expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull();
    expect(view.container.querySelector('[data-action=delete] button')).toBe(button);
    expect(button.disabled).toBe(true);
    expect(button.getAttribute('aria-hidden')).toBe('true');
    fireEvent.click(button);
    expect(onUpdate).not.toHaveBeenCalled();
    view.rerender(<RecordActions {...props} favorite={false} />);
    expect(screen.getByRole('button', { name: 'Delete' })).toBe(button);
    expect(button.disabled).toBe(false);
    fireEvent.click(button);
    expect(onUpdate).toHaveBeenCalledExactlyOnceWith('delete');
  });

  it('drops the delete button immediately without a phantom exit animation when switching to a protected record', () => {
    const props = { t: translator('en'), native: true, pinned: false, deleteLabel: 'Delete', onUpdate: vi.fn() };
    const view = render(<RecordActions {...props} recordId="rec-unprotected" favorite={false} />);
    expect(view.container.querySelector('[data-action=delete]')).not.toBeNull();
    view.rerender(<RecordActions {...props} recordId="rec-protected" favorite />);
    expect(view.container.querySelector('[data-action=delete]')).toBeNull();
    view.rerender(<RecordActions {...props} recordId="rec-unprotected-2" favorite={false} />);
    const reappeared = view.container.querySelector('[data-action=delete]');
    expect(reappeared).not.toBeNull();
    expect(reappeared?.getAttribute('data-animated')).toBeNull();
  });

  it('clips ordinary clipboard records below the pinned region with one active scroll owner', async () => {
    await mount('clipboard');
    const pane = panel();
    const scroller = pane.querySelector('.history-list')!;
    expect(pane.querySelector('.history-pinned')?.parentElement).toBe(scroller.parentElement);
    expect(scroller.contains(pane.querySelector('.history-pinned'))).toBe(false);
    expect(pane.querySelector('.history-items')?.parentElement).toBe(scroller);
    expect(pane.querySelector('.history-viewport')?.querySelectorAll('.history-list')).toHaveLength(1);
  });

  it('preserves row instances across oversized pins, keeps the scrollbar below pinned rows normally, and switches to full track on overflow', () => {
    const list = createRef<HTMLDivElement>(); const pinnedList = createRef<HTMLDivElement>();
    const onNearEnd = vi.fn();
    const view = render(<HistoryList list={list} pinnedList={pinnedList} pinned={[<article key="p" data-testid="p">Pinned</article>]} onNearEnd={onNearEnd}><article data-testid="r">Ordinary</article></HistoryList>);
    const viewport = view.container.querySelector<HTMLElement>('.history-viewport')!;
    const frame = view.container.querySelector<HTMLElement>('.history-list-frame')!;
    const content = view.container.querySelector<HTMLElement>('.history-unpinned')!;
    const scrollbar = () => view.container.querySelector<HTMLElement>('.history-scrollbar')!;
    let pinnedHeight = 80;
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, value: 200 });
    Object.defineProperty(pinnedList.current, 'offsetHeight', { configurable: true, get: () => pinnedHeight });
    Object.defineProperties(content, { clientHeight: { configurable: true, value: 120 }, scrollHeight: { configurable: true, value: 400 } });
    Object.defineProperties(frame, { clientHeight: { configurable: true, value: 200 }, scrollHeight: { configurable: true, value: 480 } });
    const pinnedRow = screen.getByTestId('p'); const ordinaryRow = screen.getByTestId('r');
    fireEvent.scroll(content);
    expect(list.current).toBe(content);
    expect(scrollbar().style.top).toBe('80px');
    expect(view.container.querySelector<HTMLElement>('.history-scrollbar-thumb')!.style.height).toBe('36px');
    fireEvent.wheel(pinnedRow, { deltaY: 3, deltaMode: 1 });
    expect(content.scrollTop).toBe(48);
    pinnedHeight = 240; fireEvent.scroll(content);
    expect(list.current).toBe(frame);
    expect(frame.scrollTop).toBe(48);
    expect(frame.contains(pinnedRow)).toBe(true);
    expect(view.container.querySelectorAll('.history-list')).toHaveLength(1);
    expect(scrollbar().style.top).toBe('');
    fireEvent.scroll(frame);
    expect(onNearEnd.mock.calls.at(-1)?.[0]).toBe(frame);
    frame.scrollTop = 100;
    pinnedHeight = 80; fireEvent.scroll(frame);
    expect(list.current).toBe(content);
    expect(content.scrollTop).toBe(100);
    expect(frame.scrollTop).toBe(0);
    expect(scrollbar().style.top).toBe('80px');
    expect(screen.getByTestId('p')).toBe(pinnedRow);
    expect(screen.getByTestId('r')).toBe(ordinaryRow);
  });

  it('aligns the real CSS scrollbar track top below the pinned separator padding in normal mode', () => {
    const styles = readFileSync('src/styles.css', 'utf8');
    const styleEl = document.createElement('style');
    styleEl.textContent = styles;
    document.head.appendChild(styleEl);
    try {
      const list = createRef<HTMLDivElement>(); const pinnedList = createRef<HTMLDivElement>();
      const view = render(<HistoryList list={list} pinnedList={pinnedList} pinned={[<article key="p" data-testid="p">Pinned</article>]} onNearEnd={() => {}}><article data-testid="r">Ordinary</article></HistoryList>);
      const viewport = view.container.querySelector<HTMLElement>('.history-viewport')!;
      const content = view.container.querySelector<HTMLElement>('.history-unpinned')!;
      expect(getComputedStyle(content).paddingTop).toBe('4px');
      Object.defineProperty(viewport, 'clientHeight', { configurable: true, value: 320 });
      Object.defineProperty(pinnedList.current, 'offsetHeight', { configurable: true, value: 80 });
      Object.defineProperties(content, { clientHeight: { configurable: true, value: 240 }, scrollHeight: { configurable: true, value: 600 } });
      fireEvent.scroll(content);
      const scrollbar = view.container.querySelector<HTMLElement>('.history-scrollbar')!;
      const computed = getComputedStyle(scrollbar);
      expect(computed.position).toBe('absolute');
      expect(computed.right).toBe('0px');
      expect(computed.width).toBe('12px');
      expect(computed.top).toBe('84px');
      view.unmount();
    } finally {
      styleEl.remove();
    }
  });

  it('uses standard arrow keys for navigation and category switching without hijacking search typing', async () => {
    await mount('clipboard');
    const input = search();
    input.focus();
    const key = (target: Element, key: string, code = key) => fireEvent.keyDown(target, { key, code });
    const firstRow = panel().querySelector<HTMLButtonElement>('.history-row-select')!;
    firstRow.focus();
    expect(key(firstRow, 'ArrowDown')).toBe(false);
    expect(document.activeElement).not.toBe(firstRow);
    expect(key(document.activeElement!, 'ArrowUp')).toBe(false);
    expect(document.activeElement).toBe(firstRow);
    // ArrowUp at the top row stays in the list and never returns focus to search.
    expect(key(firstRow, 'ArrowUp')).toBe(false);
    expect(document.activeElement).toBe(firstRow);
    input.focus();
    const trigger = filterTrigger();
    expect(trigger.dataset.filter).toBe('all');
    // Empty search allows Left/Right arrows to switch category and immediately focus the target group's first unpinned item.
    expect(key(input, 'ArrowLeft')).toBe(false);
    expect(trigger.dataset.filter).toBe('bookmark:bm-1');
    await waitFor(() => expect(document.activeElement).toBe(panel().querySelector('.history-unpinned .history-row:not([hidden]) .history-row-select')));
    expect(key(document.activeElement!, 'ArrowRight')).toBe(false);
    expect(trigger.dataset.filter).toBe('all');
    await waitFor(() => expect(document.activeElement).toBe(panel().querySelector('.history-unpinned .history-row:not([hidden]) .history-row-select')));
    // Non-empty search preserves Left/Right cursor editing instead of switching category.
    input.focus();
    fireEvent.change(input, { target: { value: 'a' } });
    expect(key(input, 'ArrowRight')).toBe(true);
    expect(trigger.dataset.filter).toBe('all');
    expect(key(input, 'ArrowLeft')).toBe(true);
    expect(fireEvent.keyDown(input, { key: 'ArrowLeft', code: 'ArrowLeft', metaKey: true, shiftKey: true })).toBe(true);
    expect(fireEvent.keyDown(input, { key: 'v', code: 'KeyV', metaKey: true, shiftKey: true })).toBe(true);
    expect(trigger.dataset.filter).toBe('all');
  });

  it('opens and closes the filter group menu with Tab from list or search while Shift-Tab and arrows remain responsive', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    const user = userEvent.setup();
    await mount('clipboard');
    const first = panel().querySelector<HTMLButtonElement>('.history-row-select')!;
    const trigger = filterTrigger();
    const detailsToggle = within(panel()).getByRole('button', { name: 'Expand preview' });
    const shortcutsBtn = within(panel()).getByRole('button', { name: 'Shortcuts' });
    await waitFor(() => expect(document.activeElement).toBe(first));

    // Shift+Tab opens the filter group menu and focuses the active filter option; plain Tab is reserved for detail views.
    expect(fireEvent.keyDown(first, { key: 'Tab', code: 'Tab' })).toBe(false);
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    expect(fireEvent.keyDown(first, { key: 'Tab', code: 'Tab', shiftKey: true })).toBe(false);
    const listbox = await screen.findByRole('listbox', { name: 'Filter records' });
    expect(document.activeElement).toBe(within(listbox).getByRole('option', { name: 'All' }));
    // Pressing Shift+Tab or Tab inside the open menu closes it and restores focus to the record row.
    fireEvent.keyDown(document.activeElement!, { key: 'Tab', code: 'Tab', shiftKey: true });
    await waitFor(() => expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull());
    expect(document.activeElement).toBe(first);

    // Shift+Tab also opens the filter group menu from the search input and restores focus on Esc.
    const input = search();
    input.focus();
    fireEvent.keyDown(input, { key: 'Tab', code: 'Tab', shiftKey: true });
    await screen.findByRole('listbox', { name: 'Filter records' });
    fireEvent.keyDown(document.activeElement!, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull());
    expect(document.activeElement).toBe(input);
    expect(trigger.dataset.filter).toBe('all');

    // ArrowDown updates the roving tabIndex to the second row, and Shift+Tab from detail pane opens the group menu.
    first.focus();
    await user.keyboard('{ArrowDown}');
    const second = panel().querySelectorAll<HTMLButtonElement>('.history-row-select')[1];
    expect(document.activeElement).toBe(second);
    expect(first.tabIndex).toBe(-1);
    expect(second.tabIndex).toBe(0);

    fireEvent.click(detailsToggle);
    const detailPane = await screen.findByRole('region', { name: 'Clipboard preview' });
    expect(detailPane).toBeTruthy();
    shortcutsBtn.focus();
    fireEvent.keyDown(shortcutsBtn, { key: 'Tab', code: 'Tab', shiftKey: true });
    await screen.findByRole('listbox', { name: 'Filter records' });
    fireEvent.keyDown(document.activeElement!, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull());
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('keeps button activation, record actions and unbound browser keys separate', async () => {
    await mount('clipboard');
    const user = userEvent.setup();
    const row = panel().querySelector<HTMLButtonElement>('.history-row-select')!;
    const trigger = filterTrigger();
    trigger.focus();
    await user.keyboard(' ');
    expect(trigger.getAttribute('aria-expanded')).toBe('true');
    expect(calls('records_details_toggle')).toHaveLength(0);
    await user.keyboard('{ArrowDown}{Enter}');
    expect(trigger.dataset.filter).toBe('text');
    selectFilter('all');
    await waitFor(() => expect(panel().querySelectorAll('.history-row:not([hidden])')).toHaveLength(2));
    row.focus();
    expect(fireEvent.keyDown(row, { key: 'Enter', code: 'Enter', shiftKey: true })).toBe(false);
    expect(fireEvent.keyDown(row, { key: 'r', code: 'KeyR', metaKey: true })).toBe(false);
    expect(fireEvent.keyDown(row, { key: 'F5', code: 'F5' })).toBe(false);
    expect(fireEvent.keyDown(row, { key: 'F3', code: 'F3' })).toBe(false);
    expect(fireEvent.keyDown(row, { key: 'ArrowDown', code: 'ArrowDown', isComposing: true })).toBe(true);
    expect(document.activeElement).toBe(row);
    expect(calls('clipboard_record_use')).toHaveLength(0);
    await user.keyboard('{Shift>}{F10}{/Shift}');
    expect(screen.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(row);
    await user.keyboard('{ContextMenu}');
    const menu = await screen.findByRole('menu', { name: 'Actions' });
    expect(menu.contains(document.activeElement)).toBe(true);
    await user.tab();
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(document.activeElement).toBe(row);
    await user.keyboard('{ContextMenu}');
    const reopenedMenu = await screen.findByRole('menu', { name: 'Actions' });
    await user.keyboard('{ArrowDown}');
    expect(reopenedMenu.contains(document.activeElement)).toBe(true);
    await user.keyboard('{Escape}');
    expect(document.activeElement).toBe(row);
    expect(calls('window_hide')).toHaveLength(0);
  });

  it('does not trap focus on the filter trigger after pointer open/dismiss so Space keeps toggling preview instead of looping the filter menu', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    await mount('clipboard');
    const user = userEvent.setup();
    const row = panel().querySelector<HTMLButtonElement>('.history-row-select')!;
    const trigger = filterTrigger();
    await waitFor(() => expect(document.activeElement).toBe(row));

    // 1. Open filter menu via mouse click from a focused row, then dismiss by clicking outside.
    await user.click(trigger);
    expect(await screen.findByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    fireEvent.pointerDown(row, { button: 0 });
    await waitFor(() => expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull());
    await flushFrames();
    expect(document.activeElement).not.toBe(trigger);
    expect(document.activeElement).toBe(row);

    // 2. Open filter menu via mouse click when focus is on document.body (e.g. hover browsing),
    //    then dismiss via outside click, Escape, and re-selecting the active option; Space must toggle preview, never loop the menu.
    row.blur();
    expect(document.activeElement).toBe(document.body);
    await user.click(trigger);
    expect(await screen.findByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    fireEvent.pointerDown(panel(), { button: 0 });
    await waitFor(() => expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull());
    await flushFrames();
    expect(document.activeElement).not.toBe(trigger);

    await user.keyboard(' ');
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    expect(calls('records_details_toggle')).toHaveLength(1);
    await user.keyboard(' ');
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    expect(calls('records_details_toggle')).toHaveLength(2);

    // Dismissing a pointer-opened menu with Escape or re-selecting unchanged option also must not park focus on trigger.
    await user.click(trigger);
    expect(await screen.findByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull());
    expect(document.activeElement).not.toBe(trigger);

    await user.click(trigger);
    const listbox = await screen.findByRole('listbox', { name: 'Filter records' });
    await user.click(within(listbox).getByRole('option', { name: 'All' }));
    await waitFor(() => expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull());
    expect(document.activeElement).not.toBe(trigger);

    await user.keyboard(' ');
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    expect(calls('records_details_toggle')).toHaveLength(3);
  });

  it('keeps an explicitly bound record shortcut ahead of the browser default guard', async () => {
    bridge.snapshot.clipboardControls.shortcuts.favorite.binding = { code: 'F10', modifiers: ['shift'] };
    await mount('clipboard');
    const row = panel().querySelector<HTMLButtonElement>('.history-row-select')!;
    row.focus();
    expect(fireEvent.keyDown(row, { key: 'F10', code: 'F10', shiftKey: true })).toBe(false);
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'clip-first', action: 'bookmark', bookmarkIds: ['bm-1'] }));
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it.each(['search', 'list'] as const)('opens clipboard with %s focus and hands off without changing the query', async (openingFocus) => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = openingFocus;
    const { shortcuts } = bridge.snapshot.clipboardControls;
    shortcuts.favorite.binding = { code: 'KeyF', modifiers: [] };
    await mount('clipboard');
    const input = search();
    const row = await waitFor(() => {
      const current = panel().querySelector<HTMLButtonElement>('[data-keyboard-current] .history-row-select');
      expect(current).not.toBeNull();
      return current!;
    });
    expect(document.activeElement).toBe(openingFocus === 'list' ? row : input);
    fireEvent.keyDown(document.activeElement!, { key: 'f', code: 'KeyF', metaKey: true });
    expect(document.activeElement).toBe(input);
    expect(fireEvent.keyDown(input, { key: 'f', code: 'KeyF' })).toBe(true);
    expect(document.activeElement).toBe(input);
    fireEvent.change(input, { target: { value: 'Saved' } });
    await waitFor(() => expect(panel().hasAttribute('data-focus-ready')).toBe(true));
    expect(fireEvent.keyDown(input, { key: 'ArrowDown', code: 'ArrowDown' })).toBe(false);
    expect(document.activeElement).toBe(row);
    expect(fireEvent.keyDown(row, { key: 'f', code: 'KeyF' })).toBe(false);
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: row.closest('article')?.dataset.recordId, action: 'bookmark', bookmarkIds: ['bm-1'] }));
    fireEvent.keyDown(document.activeElement!, { key: 'f', code: 'KeyF', metaKey: true });
    expect(document.activeElement).toBe(input);
    expect(input.value).toBe('Saved');
    expect([input.selectionStart, input.selectionEnd]).toEqual([0, 'Saved'.length]);
  });

  it.each(['search', 'list'] as const)('keeps one %s keyboard and mouse target in clipboard view', async (openingFocus) => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = openingFocus;
    await mount('clipboard');
    const rows = () => [...panel().querySelectorAll<HTMLElement>('.history-unpinned .history-row:not([hidden])')];
    await waitFor(() => expect(rows().length).toBeGreaterThan(1));
    const [first, second] = rows();
    const button = (row: HTMLElement) => row.querySelector<HTMLButtonElement>('.history-row-select')!;
    const targets = () => [...panel().querySelectorAll('[data-record-target]')].map((row) => (row as HTMLElement).dataset.recordId);
    expect(document.activeElement).toBe(openingFocus === 'list' ? button(first) : search());
    expect(targets()).toEqual([first.dataset.recordId]);
    fireEvent.mouseMove(second, { clientX: 10, clientY: 100 });
    expect(targets()).toEqual([second.dataset.recordId]);
    expect(document.activeElement).toBe(openingFocus === 'list' ? button(second) : search());
    if (openingFocus === 'search') fireEvent.keyDown(search(), { key: 'ArrowDown', code: 'ArrowDown' });
    expect(document.activeElement).toBe(button(second));
    fireEvent.keyDown(document.activeElement!, { key: 'Enter', code: 'Enter' });
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: second.dataset.recordId, action: 'activate' });
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp', code: 'ArrowUp' });
    expect(document.activeElement).toBe(button(first));
    fireEvent.mouseMove(second, { clientX: 10, clientY: 100 });
    expect(targets()).toEqual([first.dataset.recordId]);
    fireEvent.mouseMove(second, { clientX: 11, clientY: 100 });
    expect(targets()).toEqual([second.dataset.recordId]);
  });

  it('renders clipboard list rows without a header bar, timestamp, or inline action strip', async () => {
    await mount('clipboard');
    const rows = () => [...panel().querySelectorAll<HTMLElement>('.history-unpinned .history-row:not([hidden])')];
    await waitFor(() => expect(rows().length).toBeGreaterThan(1));
    for (const row of rows()) {
      expect(row.querySelector('.history-row-heading')).toBeNull();
      expect(row.querySelector('.history-row-actions')).toBeNull();
      expect(row.querySelector('time')).toBeNull();
      expect(row.querySelector('.history-origin')).toBeNull();
    }
  });

  it('falls back to search when record-list focus is preferred but no records exist', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_query') {
        const empty = { records: [], sources: {}, totalRecords: 0, hasMore: false, cursor: null };
        return { page: empty, alternate: empty };
      }
      return original(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(document.activeElement).toBe(search()));
    // Empty list + empty search still prevents typing Space without toggling details.
    expect(fireEvent.keyDown(search(), { key: ' ', code: 'Space' })).toBe(false);
    expect(calls('records_details_toggle')).toHaveLength(0);
  });

  it('opens clipboard on search with default highlight, blurs search on arrows directly into next item, and never moves back to search on ArrowUp', async () => {
    expect(bridge.snapshot.clipboardControls.recordsOpenFocus).toBe('search');
    await mount('clipboard');
    const rows = () => [...panel().querySelectorAll<HTMLButtonElement>('.history-row:not([hidden]) .history-row-select')];
    await waitFor(() => expect(document.activeElement).toBe(search()));
    await waitFor(() => expect(rows().length).toBeGreaterThan(1));
    const [firstRow, secondRow] = rows();
    expect(firstRow.closest('article')?.getAttribute('data-record-target')).toBe('true');
    // First ArrowDown from search advances directly to the second item and blurs search.
    fireEvent.keyDown(search(), { key: 'ArrowDown', code: 'ArrowDown' });
    expect(document.activeElement).toBe(secondRow);
    // ArrowUp moves back to firstRow, and pressing ArrowUp again stays on firstRow without focusing search.
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp', code: 'ArrowUp' });
    expect(document.activeElement).toBe(firstRow);
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp', code: 'ArrowUp' });
    expect(document.activeElement).toBe(firstRow);
    // Cmd+F returns focus to search; ArrowUp from search at top focuses firstRow.
    fireEvent.keyDown(document.activeElement!, { key: 'f', code: 'KeyF', metaKey: true });
    expect(document.activeElement).toBe(search());
    fireEvent.keyDown(search(), { key: 'ArrowUp', code: 'ArrowUp' });
    expect(document.activeElement).toBe(firstRow);
  });

  it('opens clipboard on the first unpinned record when pinned records exist and stops ArrowUp at the top pinned item', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    const pinned = clipboardRecords[1];
    pinned.isPinned = true;
    try {
      await mount('clipboard');
      const rows = () => [...panel().querySelectorAll<HTMLButtonElement>('.history-row:not([hidden]) .history-row-select')];
      const unpinned = rows().filter((button) => !button.closest('article')!.classList.contains('pinned'));
      const pinnedRows = rows().filter((button) => button.closest('article')!.classList.contains('pinned'));
      await waitFor(() => expect(document.activeElement).toBe(unpinned[0]));
      expect(pinnedRows.length).toBeGreaterThan(0);
      expect(document.activeElement!.closest('article')!.dataset.recordId).toBe('clip-first');
      fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp', code: 'ArrowUp' });
      expect(document.activeElement).toBe(pinnedRows[pinnedRows.length - 1]);
      fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp', code: 'ArrowUp' });
      expect(document.activeElement).toBe(pinnedRows[0]);
    } finally { pinned.isPinned = false; }
  });

  it('keeps the footer shortcut listener registered while the Command hint re-renders the panel', async () => {
    await mount('clipboard');
    const added = vi.spyOn(window, 'addEventListener');
    const removed = vi.spyOn(window, 'removeEventListener');
    fireEvent.keyDown(document.activeElement!, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(removed.mock.calls.filter(([type, , options]) => type === 'keydown' && options === true)).toHaveLength(0);
    expect(added.mock.calls.filter(([type, , options]) => type === 'keydown' && options === true)).toHaveLength(0);
    fireEvent.keyUp(document.activeElement!, { key: 'Meta', code: 'MetaLeft' });
    fireEvent.keyDown(document.activeElement!, { key: 'f', code: 'KeyF', metaKey: true });
    expect(document.activeElement).toBe(search());
  });

  it('waits for an in-flight refresh before focusing the first record on open', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    await mount('clipboard');
    const focused = (id: string) => panel().querySelector(`[data-record-id="${id}"] .history-row-select`);
    await waitFor(() => expect(document.activeElement).toBe(focused('clip-first')));
    await windowState({ clipboardVisible: false });
    (document.activeElement as HTMLElement | null)?.blur();
    const original = bridge.invoke.getMockImplementation()!;
    const before = calls('clipboard_query').length;
    let complete!: (value: unknown) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'clipboard_query'
      ? new Promise<unknown>((resolve) => { complete = resolve; })
      : original(name, args));
    clipboardRecords.unshift({ id: 'clip-newest', kind: 'text', title: '', text: 'Newest text', date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, sourceAppId: null });
    try {
      await emit('clipboard_changed', 1);
      await act(async () => {});
      expect(calls('clipboard_query')).toHaveLength(before);
      await windowState({ clipboardVisible: true, recordsFocus: 1 });
      await waitFor(() => expect(calls('clipboard_query').length).toBeGreaterThan(before));
      expect(document.activeElement).not.toBe(focused('clip-first'));
      const page = { records: [...clipboardRecords], sources: {}, totalRecords: clipboardRecords.length, hasMore: false, cursor: null };
      complete({ page, alternate: page });
      await waitFor(() => expect(document.activeElement).toBe(focused('clip-newest')));
    } finally { clipboardRecords.shift(); bridge.invoke.mockImplementation(original); }
  });

  it('opens on the first pinned record when only pinned records exist', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    clipboardRecords.forEach((record) => { record.isPinned = true; });
    try {
      await mount('clipboard');
      const first = () => panel().querySelector<HTMLButtonElement>('.history-row:not([hidden]) .history-row-select');
      await waitFor(() => expect(document.activeElement).toBe(first()));
      expect(panel().querySelector('.history-unpinned .history-row:not([hidden])')).toBeNull();
      expect(first()!.closest('article')!.classList.contains('pinned')).toBe(true);
      expect(document.activeElement).not.toBe(search());
    } finally { clipboardRecords.forEach((record) => { record.isPinned = false; }); }
  });

  it('cycles clipboard categories with left and right arrows without stealing focus to search', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    await mount('clipboard');
    const input = search();
    const firstRow = await waitFor(() => {
      const button = panel().querySelector<HTMLButtonElement>('.history-row:not([hidden]) .history-row-select');
      expect(button).not.toBeNull();
      return button!;
    });
    expect(document.activeElement).toBe(firstRow);
    const arrow = (direction: 'ArrowLeft' | 'ArrowRight', target: Element | Window = document.activeElement ?? document.body) =>
      fireEvent.keyDown(target, { key: direction, code: direction });
    const activeFilter = () => filterTrigger().dataset.filter;
    expect(activeFilter()).toBe('all');

    // Cycling from a focused record row must keep focus out of the search box across all groups.
    for (const id of ['text', 'image', 'files', 'link', 'email', 'color', 'bookmark:bm-1']) {
      expect(arrow('ArrowRight')).toBe(false);
      expect(activeFilter()).toBe(id);
      await waitFor(() => expect(panel().hasAttribute('data-focus-ready')).toBe(true));
      expect(document.activeElement).not.toBe(input);
    }
    expect(arrow('ArrowRight')).toBe(false);
    expect(activeFilter()).toBe('all');
    await waitFor(() => expect(document.activeElement).toBe(panel().querySelector('.history-row:not([hidden]) .history-row-select')));
    expect(document.activeElement).not.toBe(input);

    // Reverse from All -> Bookmark group, and also works when focus is on document.body or a row button.
    expect(arrow('ArrowLeft')).toBe(false);
    expect(activeFilter()).toBe('bookmark:bm-1');
    expect(document.activeElement).not.toBe(input);
    expect(arrow('ArrowRight', document.body)).toBe(false);
    expect(activeFilter()).toBe('all');
    await waitFor(() => expect(document.activeElement).toBe(panel().querySelector('.history-row:not([hidden]) .history-row-select')));
    expect(arrow('ArrowRight', document.activeElement!)).toBe(false);
    expect(activeFilter()).toBe('text');
    await waitFor(() => expect(document.activeElement).toBe(panel().querySelector('.history-row:not([hidden]) .history-row-select')));
    expect(document.activeElement).not.toBe(input);

    // Clicking the footer filter trigger must prevent mousedown focus theft and selecting All focuses the list, not search.
    const trigger = filterTrigger();
    expect(fireEvent.mouseDown(trigger)).toBe(false);
    selectFilter('all');
    expect(activeFilter()).toBe('all');
    await waitFor(() => expect(document.activeElement).toBe(panel().querySelector('.history-row:not([hidden]) .history-row-select')));
    expect(document.activeElement).not.toBe(input);
  });

  it('has one ordered toolbar with icon-only filter trigger left of pin and footer actions in Option A order', async () => {
    await mount('clipboard');
    const toolbar = panel().querySelector<HTMLElement>('.history-toolbar')!;
    expect(within(toolbar).getAllByRole('button').map((button) => button.getAttribute('aria-label'))).toEqual(['Filter records: All', 'Pin window', 'Expand preview']);
    expect(within(toolbar).queryByRole('button', { name: 'Clipboard' })).toBeNull();
    expect(within(toolbar).queryByRole('button', { name: 'Translations' })).toBeNull();
    const trigger = filterTrigger();
    expect(toolbar.contains(trigger)).toBe(true);
    expect(trigger.closest('.history-footer')).toBeNull();
    expect(panel().querySelector('.history-footer .history-filters')).toBeNull();
    const footerActions = panel().querySelector<HTMLElement>('.history-footer .history-footer-actions')!;
    expect(within(footerActions).getAllByRole('button').map((button) => button.getAttribute('aria-label'))).toEqual(['Clear History', 'Shortcuts', 'Open Settings']);
    fireEvent.click(within(footerActions).getByRole('button', { name: 'Open Settings' }));
    await waitFor(() => expect(calls('window_show').some(([, args]) => (args as { target?: string })?.target === 'settings')).toBe(true));
    selectFilter('bookmark:bm-1');
    expect(trigger.dataset.filter).toBe('bookmark:bm-1');
    await waitFor(() => expect(within(panel()).getByText('1 record')).toBeTruthy());
  });

  it('retains clipboard search and active filter by default on session change and clears them when disabled', async () => {
    await mount('clipboard');
    fireEvent.change(search(), { target: { value: 'text' } });
    selectFilter('bookmark:bm-1');
    expect(search().value).toBe('text');
    await windowState({ recordsSession: 1 });
    expect(search().value).toBe('text');
    expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1');

    await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, keepSearchOnHide: false, keepFilterOnHide: false });
    await windowState({ recordsSession: 2 });
    expect(search().value).toBe('');
    expect(filterTrigger().dataset.filter).toBe('all');

    await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, keepSearchOnHide: false, keepFilterOnHide: true });
    fireEvent.change(search(), { target: { value: 'text' } });
    selectFilter('bookmark:bm-1');
    await windowState({ recordsSession: 3 });
    expect(search().value).toBe('');
    expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1');
  });

  it('restores each filter scroll position and resets it when the search changes', async () => {
    await mount('clipboard');
    const list = panel().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(list, { clientHeight: { configurable: true, value: 100 }, scrollHeight: { configurable: true, value: 1000 } });
    list.scrollTop = 260; fireEvent.scroll(list);
    selectFilter('bookmark:bm-1');
    expect(list.scrollTop).toBe(0);
    list.scrollTop = 70; fireEvent.scroll(list);
    selectFilter('all');
    expect(list.scrollTop).toBe(260);
    fireEvent.change(search(), { target: { value: 'Saved' } });
    expect(list.scrollTop).toBe(0);
  });

  it('handles macOS Copy event to copy the focused record without invoking paste', async () => {
    await mount('clipboard');
    const selected = panel().querySelector<HTMLButtonElement>('.history-row-select')!;
    selected.focus();
    expect(fireEvent.copy(selected)).toBe(false);
    await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(1));
    expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'clip-first' });
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it.each(['search', 'list'] as const)('restores the %s opening target on explicit clipboard entry without stealing focus during normal updates', async (openingFocus) => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = openingFocus;
    await mount('clipboard');
    const target = () => openingFocus === 'list'
      ? panel().querySelector<HTMLButtonElement>('[data-record-id="clip-first"] .history-row-select')
      : search();
    expect(document.activeElement).toBe(target());
    const pin = within(panel()).getByRole('button', { name: 'Pin window' }); pin.focus();
    await windowState({ clipboardWidth: 420 });
    expect(document.activeElement).toBe(pin);
    await windowState({ recordsFocus: 1 });
    expect(document.activeElement).toBe(target());
  });

  it('keeps clipboard text unchanged and pastes clicked records', async () => {
    await mount('clipboard');
    await waitFor(() => expect(within(panel()).getByRole('button', { name: 'Clipboard: Saved text' })).toBeTruthy());
    fireEvent.click(within(panel()).getByRole('button', { name: 'Clipboard: Saved text' }));
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'clip-first', action: 'activate' });
    expect(calls('translation_run')).toHaveLength(0);
  });

  it.each(['Cancel', 'Discard', 'Save'] as const)('protects an unsaved note before global navigation: %s', async (choice) => {
    await mount('clipboard');
    const row = await screen.findByRole('button', { name: 'Clipboard: Saved text' });
    fireEvent.contextMenu(row.closest('article')!); fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    const input = await screen.findByRole('textbox', { name: 'Content' });
    fireEvent.change(input, { target: { value: 'Changed content' } });
    await waitFor(() => expect(calls('records_editor_set').at(-1)?.[1]).toEqual({ dirty: true, open: true }));
    await emit('records_navigation_requested', null);
    const confirmation = screen.getByRole('alertdialog', { name: 'Save Changes?' });
    fireEvent.click(within(confirmation).getByRole('button', { name: choice }));
    await waitFor(() => expect(calls('records_navigation_resolve').at(-1)?.[1]).toEqual({ proceed: choice !== 'Cancel' }));
    if (choice === 'Cancel') expect(screen.getByRole('textbox', { name: 'Content' })).toHaveProperty('value', 'Changed content');
    else expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull();
    expect(savedText).toBe(choice === 'Save' ? 'Changed content' : 'Saved text');
  });

  it('keeps edits and pending navigation when saving fails', async () => {
    failSave = true;
    await mount('clipboard');
    fireEvent.contextMenu((await screen.findByRole('button', { name: 'Clipboard: Saved text' })).closest('article')!);
    fireEvent.click(screen.getByRole('menuitem', { name: 'Note' }));
    fireEvent.change(await screen.findByRole('textbox', { name: 'Content' }), { target: { value: 'Retained edit' } });
    await emit('records_navigation_requested', null);
    fireEvent.click(within(screen.getByRole('alertdialog')).getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(within(screen.getByRole('alertdialog')).getByRole('alert').textContent).toContain('preserved'));
    expect(calls('records_navigation_resolve')).toHaveLength(0);
    expect((screen.getByRole('textbox', { name: 'Content', hidden: true }) as HTMLTextAreaElement).value).toBe('Retained edit');
  });

  it('virtualizes deep pages in HistoryList while keeping pinned rows, scroll padding, and scrollToId accurate', () => {
    const listRef = createRef<HTMLDivElement>();
    const pinnedRef = createRef<HTMLDivElement>();
    const handleRef = createRef<HistoryListHandle>();
    const items = Array.from({ length: 240 }, (_, index) => ({ id: `row-${index}`, text: `Deep record ${index}` }));
    const pinned = [<article key="pin-0" data-record-id="pin-0" className="history-row pinned">Pinned 0</article>];
    const renderItem = (item: { id: string; text: string }, tabbable: boolean) => (
      <article key={item.id} data-record-id={item.id} className="history-row">
        <button type="button" className="history-row-select" tabIndex={tabbable ? 0 : -1}>{item.text}</button>
      </article>
    );
    const view = render(
      <HistoryList
        list={listRef}
        pinnedList={pinnedRef}
        handleRef={handleRef}
        pinned={pinned}
        virtualItems={{ items, itemKey: (item) => item.id, renderItem, tabStopId: 'row-0' }}
        onNearEnd={() => {}}
      />,
    );
    const scroller = view.container.querySelector<HTMLElement>('.history-list')!;
    const itemsBox = view.container.querySelector<HTMLElement>('.history-items')!;
    expect(itemsBox.dataset.virtualized).toBe('true');
    expect(itemsBox.querySelector('[data-record-id="row-0"]')).not.toBeNull();
    expect(itemsBox.querySelectorAll('.history-row').length).toBeLessThan(24);

    Object.defineProperties(scroller, {
      clientHeight: { configurable: true, value: 400 },
      scrollHeight: { configurable: true, value: 240 * DEFAULT_ROW_HEIGHT },
    });
    fireEvent.scroll(scroller);

    expect(itemsBox.dataset.virtualized).toBe('true');
    const mountedAtTop = itemsBox.querySelectorAll('.history-row').length;
    expect(mountedAtTop).toBeGreaterThan(0);
    expect(mountedAtTop).toBeLessThan(60);
    expect(view.container.querySelector('[data-record-id="pin-0"]')).not.toBeNull();
    expect(view.container.querySelector('[data-record-id="row-0"]')).not.toBeNull();
    expect(view.container.querySelector('[data-record-id="row-200"]')).toBeNull();
    expect(itemsBox.querySelector('button[tabindex="0"]')?.closest('article')?.dataset.recordId).toBe('row-0');
    expect(parseFloat(itemsBox.style.paddingTop)).toBe(0);
    expect(parseFloat(itemsBox.style.paddingBottom)).toBeGreaterThan(180 * DEFAULT_ROW_HEIGHT);

    scroller.scrollTop = 180 * DEFAULT_ROW_HEIGHT;
    fireEvent.scroll(scroller);
    expect(itemsBox.querySelectorAll('.history-row').length).toBeLessThan(60);
    expect(view.container.querySelector('[data-record-id="row-180"]')).not.toBeNull();
    expect(view.container.querySelector('[data-record-id="row-0"]')).toBeNull();
    const tabStops = itemsBox.querySelectorAll('button[tabindex="0"]');
    expect(tabStops).toHaveLength(1);
    expect(tabStops[0].closest('article')?.dataset.recordId).toBe('row-180');
    expect(parseFloat(itemsBox.style.paddingTop)).toBeGreaterThan(140 * DEFAULT_ROW_HEIGHT);

    const deepRows = [...itemsBox.querySelectorAll('.history-row')];
    Object.defineProperties(scroller, { clientHeight: { configurable: true, value: 0 }, scrollHeight: { configurable: true, value: 0 } });
    fireEvent.scroll(scroller);
    const hiddenRows = [...itemsBox.querySelectorAll('.history-row')];
    expect(hiddenRows).toHaveLength(deepRows.length);
    expect(hiddenRows.every((row, index) => row === deepRows[index])).toBe(true);
    Object.defineProperties(scroller, { clientHeight: { configurable: true, value: 400 }, scrollHeight: { configurable: true, value: 240 * DEFAULT_ROW_HEIGHT } });
    fireEvent.scroll(scroller);
    expect(scroller.scrollTop).toBe(180 * DEFAULT_ROW_HEIGHT);
    expect(view.container.querySelector('[data-record-id="row-180"]')).toBe(deepRows.find((row) => row.getAttribute('data-record-id') === 'row-180'));

    act(() => {
      expect(handleRef.current?.scrollToId('row-20')).toBe(true);
    });
    expect(view.container.querySelector('[data-record-id="row-20"]')).not.toBeNull();
    expect(view.container.querySelector('[data-record-id="row-180"]')).toBeNull();
  });

  it('does not mount a large retained pool of hidden pins or ordinary rows when filtering before measurement', async () => {
    const records = Array.from({ length: 80 }, (_, i) => ({
      ...clipboardRecords[0],
      id: `filtered-${i}`,
      isPinned: i < 40,
      isFavorite: i === 1 || i === 39 || i === 79,
      bookmarkId: i === 1 || i === 39 || i === 79 ? 'bm-1' : null,
    }));
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name !== 'clipboard_query') return original(name, args);
      const { bookmarkId, favoritesOnly } = (args ?? {}) as { bookmarkId?: string; favoritesOnly?: boolean };
      const page = (rows: typeof records) => ({ records: rows, sources: {}, totalRecords: rows.length, hasMore: false, cursor: null });
      const active = Boolean(bookmarkId || favoritesOnly);
      return { page: page(active ? records.filter((record) => record.bookmarkId === 'bm-1') : records), alternate: page(records.filter((record) => record.bookmarkId === 'bm-1')) };
    });
    await mount('clipboard');
    const pins = () => panel().querySelectorAll('.history-pinned .history-row');
    await waitFor(() => expect(pins()).toHaveLength(40));
    const firstFavorite = pins()[1];
    const queries = calls('clipboard_query').length;
    selectFilter('bookmark:bm-1');
    await waitFor(() => expect([...pins()].map((row) => row.getAttribute('data-record-id'))).toEqual(['filtered-1', 'filtered-39']));
    expect(pins()[0]).toBe(firstFavorite);
    expect(panel().querySelectorAll('.history-items .history-row')).toHaveLength(1);
    expect(panel().querySelector('.history-items [data-record-id="filtered-79"]')).not.toBeNull();
    const afterBookmarkQueries = calls('clipboard_query').length;
    selectFilter('all');
    expect(pins()).toHaveLength(40);
    expect(pins()[1]).toBe(firstFavorite);
    expect(calls('clipboard_query')).toHaveLength(afterBookmarkQueries);
  });

  it('virtualizes deep pages in Clipboard view', async () => {
    const deepClipboard = [
      { id: 'clip-pin', kind: 'text', title: '', text: 'Pinned clip', date: '2026-11-15T12:00:00Z', isFavorite: false, isPinned: true, sourceAppId: null },
      ...Array.from({ length: 220 }, (_, i) => ({
        id: `clip-${i}`, kind: 'text', title: '', text: `Deep clip ${i}`, date: '2026-11-15T11:00:00Z', isFavorite: false, isPinned: false, sourceAppId: null,
      })),
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_query') {
        const page = { records: deepClipboard, sources: {}, totalRecords: deepClipboard.length, hasMore: false, cursor: null };
        return { page, alternate: { records: [], sources: {}, totalRecords: 0, hasMore: false, cursor: null } };
      }
      return original(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(panel().querySelector('[data-record-id="clip-0"]')).not.toBeNull());
    const clipList = panel().querySelector<HTMLElement>('.history-list')!;
    const clipItems = panel().querySelector<HTMLElement>('.history-items')!;
    Object.defineProperties(clipList, {
      clientHeight: { configurable: true, value: 400 },
      scrollHeight: { configurable: true, value: 220 * DEFAULT_ROW_HEIGHT },
    });
    fireEvent.scroll(clipList);
    expect(clipItems.dataset.virtualized).toBe('true');
    expect(clipItems.querySelectorAll('.history-row').length).toBeLessThan(60);
    expect(panel().querySelector('[data-record-id="clip-pin"]')).not.toBeNull();
    clipList.scrollTop = 160 * DEFAULT_ROW_HEIGHT;
    fireEvent.scroll(clipList);
    expect(panel().querySelector('[data-record-id="clip-160"]')).not.toBeNull();
    expect(panel().querySelector('[data-record-id="clip-0"]')).toBeNull();
  });

  it('focuses the first unpinned record (or first pinned when only pinned exist) and resets scroll immediately on arrow category switch', async () => {
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    const grouped = [
      { id: 'pin-text-fav', kind: 'text', title: '', text: 'Pinned favorite text', date: '2026-11-15T12:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: true, sourceAppId: null },
      { id: 'pin-img-only', kind: 'image', title: '', text: '', date: '2026-11-15T11:50:00Z', isFavorite: false, bookmarkId: null, isPinned: true, sourceAppId: null },
      { id: 'unpin-text-1', kind: 'text', title: '', text: 'First ordinary text', date: '2026-11-15T11:40:00Z', isFavorite: false, bookmarkId: null, isPinned: false, sourceAppId: null },
      { id: 'unpin-text-fav-1', kind: 'text', title: '', text: 'First ordinary favorite', date: '2026-11-15T11:30:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false, sourceAppId: null },
      { id: 'unpin-text-fav-2', kind: 'text', title: '', text: 'Second ordinary favorite', date: '2026-11-15T11:20:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false, sourceAppId: null },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_query') {
        const { favoritesOnly = false, bookmarkId, kind } = (args ?? {}) as { favoritesOnly?: boolean; bookmarkId?: string; kind?: string };
        const filter = (fav: boolean) => grouped.filter((r) => (!fav || r.bookmarkId === 'bm-1' || r.isFavorite) && (!kind || r.kind === kind));
        const active = Boolean(favoritesOnly || bookmarkId);
        const page = (list: typeof grouped) => ({ records: list, sources: {}, totalRecords: list.length, hasMore: false, cursor: null });
        return { page: page(filter(active)), alternate: page(filter(!active)) };
      }
      if (name === 'clipboard_record_detail') {
        const { recordId } = args as { recordId: string };
        const found = grouped.find((r) => r.id === recordId);
        if (!found) throw new Error('not_found');
        return { ...found, sourceApp: null, width: null, height: null, size: null, characterCount: found.text.length, files: [] };
      }
      return original(name, args);
    });

    await mount('clipboard');
    const rowButton = (id: string) => panel().querySelector<HTMLButtonElement>(`[data-record-id="${id}"] .history-row-select`);
    await waitFor(() => expect(document.activeElement).toBe(rowButton('unpin-text-1')));

    // Expand details and move focus to the pinned record + scroll down.
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailVisible).toBe(true));
    const list = panel().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(list, { clientHeight: { configurable: true, value: 120 }, scrollHeight: { configurable: true, value: 800 } });
    list.scrollTop = 240;
    fireEvent.scroll(list);
    act(() => rowButton('pin-text-fav')!.focus());
    expect(document.activeElement).toBe(rowButton('pin-text-fav'));

    // ArrowLeft -> Bookmark group (has both pinned & unpinned): must immediately land on first unpinned item, not pinned!
    expect(fireEvent.keyDown(document.activeElement!, { key: 'ArrowLeft', code: 'ArrowLeft' })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(rowButton('unpin-text-fav-1')));
    expect(panel().querySelector('[data-record-id="unpin-text-fav-1"]')?.hasAttribute('data-record-target')).toBe(true);
    expect(bridge.snapshot.window.clipboardDetailId).toBe('unpin-text-fav-1');

    // ArrowRight -> back to All, then Text (has pinned + unpinned): lands on first unpinned text.
    expect(fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(rowButton('unpin-text-1')));
    expect(fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(rowButton('unpin-text-1')));
    expect(bridge.snapshot.window.clipboardDetailId).toBe('unpin-text-1');

    // ArrowRight -> Images (ONLY pinned record exists): must focus the first pinned record!
    expect(fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(rowButton('pin-img-only')));
    expect(panel().querySelector('[data-record-id="pin-img-only"]')?.hasAttribute('data-record-target')).toBe(true);
    expect(bridge.snapshot.window.clipboardDetailId).toBe('pin-img-only');

    // ArrowRight -> Files (empty), Links (empty), Emails (empty), Colors (empty), Bookmark group, then All (previously scrolled to 240): must reset scroll to 0 and focus first unpinned!
    for (const expectedFilter of ['files', 'link', 'email', 'color']) {
      expect(fireEvent.keyDown(document.activeElement ?? document.body, { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
      expect(filterTrigger().dataset.filter).toBe(expectedFilter);
      await waitFor(() => expect(panel().querySelector('.clipboard-empty')).toBeTruthy());
    }
    expect(fireEvent.keyDown(document.activeElement ?? document.body, { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
    expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1');
    await waitFor(() => expect(document.activeElement).toBe(rowButton('unpin-text-fav-1')));
    expect(fireEvent.keyDown(document.activeElement ?? document.body, { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(rowButton('unpin-text-1')));
    expect(list.scrollTop).toBe(0);
    expect(bridge.snapshot.window.clipboardDetailId).toBe('unpin-text-1');
  });

  it('synchronously re-mounts and focuses index 0 when arrow-switching back to a deeply scrolled virtualized list and previews filtered totalRecords', async () => {
    bridge.snapshot.bookmarkGroups = [
      { id: 'bm-1', name: 'Tag 1', color: 'amber', position: 0, createdAt: 1 },
    ];
    const deep = Array.from({ length: 220 }, (_, index) => ({
      id: `clip-${index}`,
      kind: index < 2 ? 'image' : 'text',
      title: '',
      text: index < 2 ? '' : `Clipboard item ${index}`,
      date: `2026-11-15T12:${String(Math.floor(index / 60)).padStart(2, '0')}:${String(index % 60).padStart(2, '0')}Z`,
      isFavorite: index === 0,
      bookmarkId: index === 0 ? 'bm-1' : null,
      isPinned: false,
      sourceAppId: null,
    }));
    let holdImagesQuery: (() => void) | null = null;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_query') {
        const { favoritesOnly = false, bookmarkId, kind } = (args ?? {}) as { favoritesOnly?: boolean; bookmarkId?: string; kind?: string };
        if (kind === 'image') {
          await new Promise<void>((resolve) => { holdImagesQuery = resolve; });
        }
        const filter = (onlyBm: boolean) => deep.filter((r) => (!onlyBm || r.bookmarkId === 'bm-1' || r.isFavorite) && (!kind || r.kind === kind));
        const active = Boolean(bookmarkId || favoritesOnly);
        const page = (list: typeof deep) => ({ records: list, sources: {}, totalRecords: list.length, hasMore: false, cursor: null });
        return { page: page(filter(active)), alternate: page(filter(!active)) };
      }
      return original(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(panel().querySelector('[data-record-id="clip-0"]')).toBeTruthy());

    // Scroll deep into the virtualized list so clip-0 is unmounted.
    const list = panel().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(list, {
      clientHeight: { configurable: true, value: 360 },
      scrollHeight: { configurable: true, value: 220 * DEFAULT_ROW_HEIGHT },
    });
    list.scrollTop = 160 * DEFAULT_ROW_HEIGHT;
    fireEvent.scroll(list);
    await waitFor(() => expect(panel().querySelector('[data-record-id="clip-0"]')).toBeNull());
    expect(panel().querySelector('[data-record-id="clip-160"]')).toBeTruthy();

    // Switch to bookmark group (ArrowLeft from All), then back to All (ArrowRight): must synchronously reset scroll and focus clip-0.
    fireEvent.keyDown(document.activeElement ?? panel(), { key: 'ArrowLeft', code: 'ArrowLeft' });
    await waitFor(() => expect(document.activeElement).toBe(panel().querySelector('[data-record-id="clip-0"] .history-row-select')));

    fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight', code: 'ArrowRight' });
    await waitFor(() => expect(document.activeElement).toBe(panel().querySelector('[data-record-id="clip-0"] .history-row-select')));
    expect(list.scrollTop).toBe(0);

    // Switching to an uncached category (Images) hides stale totalRecords ('—') while loading, then displays 2 records.
    selectFilter('image');
    await waitFor(() => expect(panel().querySelector('.history-record-count')?.textContent).toBe('—'));
    await act(async () => { holdImagesQuery?.(); });
    await waitFor(() => expect(panel().querySelector('.history-record-count')?.textContent).toBe('2 records'));
  });

  it('allows Tab and Shift+Tab between multiple focusables inside role="dialog" FloatingPanel and dismisses past boundaries', async () => {
    const user = userEvent.setup();
    function DialogHarness() {
      const [open, setOpen] = useState(false);
      const anchor = useRef<HTMLButtonElement>(null);
      return <>
        <button ref={anchor} type="button" onClick={() => setOpen(true)}>Open Dialog</button>
        {open && <FloatingPanel anchor={anchor} onClose={() => setOpen(false)} label="Multi Control" role="dialog" width={240} side="bottom">
          <input aria-label="Filter text" />
          <button type="button">Reset</button>
          <button type="button">Done</button>
        </FloatingPanel>}
      </>;
    }
    render(<DialogHarness />);
    const trigger = screen.getByRole('button', { name: 'Open Dialog' });
    await user.click(trigger);
    const dialog = screen.getByRole('dialog', { name: 'Multi Control' });
    const input = within(dialog).getByRole('textbox', { name: 'Filter text' });
    const reset = within(dialog).getByRole('button', { name: 'Reset' });
    const done = within(dialog).getByRole('button', { name: 'Done' });

    expect(document.activeElement).toBe(input);
    await user.tab();
    expect(document.activeElement).toBe(reset);
    await user.tab();
    expect(document.activeElement).toBe(done);
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(reset);
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(input);

    // Shift+Tab past first focusable closes and restores focus to trigger.
    await user.tab({ shift: true });
    expect(screen.queryByRole('dialog', { name: 'Multi Control' })).toBeNull();
    expect(document.activeElement).toBe(trigger);

    // Tab past last focusable closes and restores focus to trigger; Esc also dismisses.
    await user.click(trigger);
    const reopened = screen.getByRole('dialog', { name: 'Multi Control' });
    within(reopened).getByRole('button', { name: 'Done' }).focus();
    await user.tab();
    expect(screen.queryByRole('dialog', { name: 'Multi Control' })).toBeNull();
    expect(document.activeElement).toBe(trigger);

    await user.click(trigger);
    expect(screen.getByRole('dialog', { name: 'Multi Control' })).toBeTruthy();
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: 'Multi Control' })).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });
});
