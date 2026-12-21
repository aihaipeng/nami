// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
import { BookmarkGroupDialog } from './BookmarkGroupDialog';
import { BookmarkPickerDialog } from './BookmarkPickerDialog';
import {
  MAX_RECORD_BOOKMARKS,
  bookmarkColorVar,
  resolveRecordBookmarkIds,
  usedBookmarkColors,
  type BookmarkGroup,
} from '../shared/bookmarks';
import { BookmarkTagIcon } from '../shared/BookmarkTagIcon';
import { translator } from '../shared/i18n';

const t = translator('en');
const tZh = translator('zh-CN');

const groups: BookmarkGroup[] = [
  { id: 'g1', name: 'Work', color: 'azure', position: 0, createdAt: 1 },
  { id: 'g2', name: 'Code', color: 'emerald', position: 1, createdAt: 2 },
  { id: 'g3', name: 'Docs', color: 'crimson', position: 2, createdAt: 3 },
  { id: 'g4', name: 'Ops', color: 'amber', position: 3, createdAt: 4 },
];

afterEach(() => {
  cleanup();
  document.querySelectorAll('style[data-test-css]').forEach((el) => el.remove());
});

describe('multi-tag helpers', () => {
  it('deduplicates, preserves order, filters by valid groups, and caps at 3', () => {
    expect(resolveRecordBookmarkIds({ bookmarkIds: ['g1', 'g2', 'g1', 'missing', 'g3', 'g4'] }, groups))
      .toEqual(['g1', 'g2', 'g3']);
    expect(resolveRecordBookmarkIds({ bookmarkId: 'g2' }, groups)).toEqual(['g2']);
    expect(resolveRecordBookmarkIds({ bookmarkId: 'g2', bookmarkIds: [] }, groups)).toEqual(['g2']);
    expect(resolveRecordBookmarkIds(null, groups)).toEqual([]);
  });

  it('tracks occupied colors excluding the edited group id', () => {
    const usedForCreate = usedBookmarkColors(groups);
    expect(usedForCreate.get('azure')?.id).toBe('g1');
    expect(usedForCreate.get('emerald')?.id).toBe('g2');
    expect(usedForCreate.has('violet')).toBe(false);

    const usedForEdit = usedBookmarkColors(groups, 'g1');
    expect(usedForEdit.has('azure')).toBe(false);
    expect(usedForEdit.get('emerald')?.id).toBe('g2');
  });
});

describe('BookmarkTagIcon', () => {
  it('keeps 0/1-tag icons as HistoryIcon and renders unified prism gradient for 2+ tags', () => {
    const { container: zero } = render(<BookmarkTagIcon colors={[]} />);
    expect(zero.querySelector('.history-symbol[data-symbol="bookmark"]')).toBeTruthy();
    expect(zero.querySelector('svg')).toBeNull();

    const { container: one } = render(<BookmarkTagIcon colors={['azure']} />);
    expect(one.querySelector('.history-symbol[data-symbol="bookmark.fill"]')).toBeTruthy();
    expect(one.querySelector('svg')).toBeNull();

    const expectedColors = [
      bookmarkColorVar('azure'),
      bookmarkColorVar('violet'),
      bookmarkColorVar('magenta'),
      bookmarkColorVar('coral'),
    ];

    const { container: two } = render(<BookmarkTagIcon colors={['azure', 'crimson']} size={14} />);
    const twoStops = [...two.querySelectorAll('linearGradient stop')];
    expect(twoStops.map((s) => s.getAttribute('offset'))).toEqual(['0%', '34%', '68%', '100%']);
    expect(twoStops.map((s) => s.getAttribute('stop-color'))).toEqual(expectedColors);

    const { container: three } = render(<BookmarkTagIcon colors={['amber', 'emerald', 'violet']} size={14} />);
    const threeStops = [...three.querySelectorAll('linearGradient stop')];
    expect(threeStops.map((s) => s.getAttribute('offset'))).toEqual(['0%', '34%', '68%', '100%']);
    expect(threeStops.map((s) => s.getAttribute('stop-color'))).toEqual(expectedColors);
  });
});

describe('BookmarkGroupDialog color uniqueness', () => {
  it('disables occupied colors with label and skips them on arrow navigation', () => {
    const onSaved = vi.fn();
    render(
      <BookmarkGroupDialog
        mode="create"
        groups={groups}
        portalTarget={document.body}
        t={t}
        onCancel={vi.fn()}
        onSaved={onSaved}
      />,
    );

    const azureSwatch = document.querySelector<HTMLButtonElement>('[data-color="azure"]')!;
    expect(azureSwatch.disabled).toBe(true);
    expect(azureSwatch.dataset.occupied).toBe('true');
    expect(azureSwatch.getAttribute('aria-label')).toContain('Work');

    const violetSwatch = document.querySelector<HTMLButtonElement>('[data-color="violet"]')!;
    expect(violetSwatch.disabled).toBe(false);
    expect(violetSwatch.getAttribute('aria-checked')).toBe('true');

    // Moving right from violet skips occupied crimson/amber/emerald? Check actual order:
    // crimson(occupied), coral(free), amber(occupied), emerald(occupied), teal(free), azure(occupied), violet(selected), magenta(free)...
    fireEvent.keyDown(violetSwatch, { key: 'ArrowRight' });
    expect(document.querySelector<HTMLButtonElement>('[data-color="magenta"]')?.getAttribute('aria-checked')).toBe('true');
  });

  it('uses localized occupied color label in zh-CN', () => {
    render(
      <BookmarkGroupDialog
        mode="create"
        groups={groups}
        portalTarget={document.body}
        t={tZh}
        onCancel={vi.fn()}
        onSaved={vi.fn()}
      />,
    );
    const azureSwatch = document.querySelector<HTMLButtonElement>('[data-color="azure"]')!;
    expect(azureSwatch.getAttribute('title')).toContain('Work');
  });
});

describe('BookmarkPickerDialog multi-select flow', () => {
  it('toggles up to 3 tags, shows count, dims extras, preserves order, and commits on Confirm', () => {
    const onConfirm = vi.fn();
    const onCancel = vi.fn();
    render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={['g1', 'g2']}
        portalTarget={document.body}
        t={t}
        onCancel={onCancel}
        onConfirm={onConfirm}
      />,
    );

    expect(document.querySelector('.bookmark-picker-count')?.textContent).toBe(`2/${MAX_RECORD_BOOKMARKS}`);
    expect(screen.getByRole('listbox').getAttribute('aria-multiselectable')).toBe('true');

    const g3Btn = document.querySelector<HTMLButtonElement>('[data-bookmark-id="g3"]')!;
    const g4Btn = document.querySelector<HTMLButtonElement>('[data-bookmark-id="g4"]')!;
    fireEvent.click(g3Btn);

    expect(document.querySelector('.bookmark-picker-count')?.textContent).toBe(`3/${MAX_RECORD_BOOKMARKS}`);
    expect(g4Btn.dataset.limitDisabled).toBe('true');
    expect(g4Btn.getAttribute('aria-disabled')).toBe('true');

    // Clicking disabled 4th option does not add it.
    fireEvent.click(g4Btn);
    expect(document.querySelector('.bookmark-picker-count')?.textContent).toBe(`3/${MAX_RECORD_BOOKMARKS}`);

    // Confirm commits in exact addition order [g1, g2, g3].
    fireEvent.click(document.querySelector<HTMLButtonElement>('[data-picker-action="confirm"]')!);
    expect(onConfirm).toHaveBeenCalledWith(['g1', 'g2', 'g3']);
    expect(onCancel).not.toHaveBeenCalled();
  });

  it('supports Space toggling and Clear All Tags option', () => {
    const onConfirm = vi.fn();
    render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={['g1', 'g2']}
        portalTarget={document.body}
        t={t}
        onCancel={vi.fn()}
        onConfirm={onConfirm}
      />,
    );

    const g2Btn = document.querySelector<HTMLButtonElement>('[data-bookmark-id="g2"]')!;
    g2Btn.focus();
    fireEvent.keyDown(window, { key: ' ' });
    expect(document.querySelector('.bookmark-picker-count')?.textContent).toBe('1/3');

    const removeBtn = document.querySelector<HTMLButtonElement>('[data-bookmark-action="remove"]')!;
    expect(removeBtn.textContent).toContain('Clear All Tags');
    fireEvent.click(removeBtn);
    expect(onConfirm).toHaveBeenCalledWith([]);
  });

  it('commits selected tags when pointer passes over Clear All Tags and leaves the list', () => {
    const onConfirm = vi.fn();
    const onCancel = vi.fn();
    const onCreateGroup = vi.fn();
    render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={['g1', 'g2']}
        portalTarget={document.body}
        t={t}
        onCancel={onCancel}
        onConfirm={onConfirm}
        onCreateGroup={onCreateGroup}
      />,
    );

    fireEvent.click(document.querySelector<HTMLButtonElement>('[data-bookmark-id="g3"]')!);
    expect(document.querySelector('.bookmark-picker-count')?.textContent).toBe('3/3');

    const removeBtn = document.querySelector<HTMLButtonElement>('[data-bookmark-action="remove"]')!;
    const confirmBtn = document.querySelector<HTMLButtonElement>('[data-picker-action="confirm"]')!;
    fireEvent.pointerMove(removeBtn, { clientX: 40, clientY: 160 });
    expect(confirmBtn.classList.contains('clipboard-delete-confirm-action')).toBe(false);

    fireEvent.pointerLeave(document.querySelector('.bookmark-picker-list')!);
    expect(removeBtn.dataset.active).not.toBe('true');

    fireEvent.click(confirmBtn);
    expect(onConfirm).toHaveBeenCalledWith(['g1', 'g2', 'g3']);
    expect(onCancel).not.toHaveBeenCalled();
    expect(onCreateGroup).not.toHaveBeenCalled();
  });

  it('always commits selected tags from Confirm even if Create is active and commits on pointer-leave + Enter', () => {
    const onConfirmCreate = vi.fn();
    const onCreateGroup = vi.fn();
    const first = render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={[]}
        portalTarget={document.body}
        t={t}
        onCancel={vi.fn()}
        onConfirm={onConfirmCreate}
        onCreateGroup={onCreateGroup}
      />,
    );

    fireEvent.click(document.querySelector<HTMLButtonElement>('[data-bookmark-id="g1"]')!);
    fireEvent.pointerMove(document.querySelector<HTMLButtonElement>('[data-bookmark-action="create"]')!, { clientX: 40, clientY: 140 });
    fireEvent.click(document.querySelector<HTMLButtonElement>('[data-picker-action="confirm"]')!);
    expect(onCreateGroup).not.toHaveBeenCalled();
    expect(onConfirmCreate).toHaveBeenCalledWith(['g1']);

    first.unmount();

    const onConfirmEnter = vi.fn();
    render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={['g1', 'g2']}
        portalTarget={document.body}
        t={t}
        onCancel={vi.fn()}
        onConfirm={onConfirmEnter}
        onCreateGroup={vi.fn()}
      />,
    );

    fireEvent.click(document.querySelector<HTMLButtonElement>('[data-bookmark-id="g3"]')!);
    fireEvent.pointerMove(document.querySelector<HTMLButtonElement>('[data-bookmark-action="remove"]')!, { clientX: 40, clientY: 160 });
    fireEvent.pointerLeave(document.querySelector('.bookmark-picker-list')!);
    fireEvent.keyDown(window, { key: 'Enter' });
    expect(onConfirmEnter).toHaveBeenCalledWith(['g1', 'g2', 'g3']);
  });

  it('clears active row when focusing footer buttons while preserving keyboard instant clear', () => {
    const onConfirmFooter = vi.fn();
    const first = render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={['g1', 'g2']}
        portalTarget={document.body}
        t={t}
        onCancel={vi.fn()}
        onConfirm={onConfirmFooter}
        onCreateGroup={vi.fn()}
      />,
    );

    fireEvent.click(document.querySelector<HTMLButtonElement>('[data-bookmark-id="g3"]')!);
    const removeBtn = document.querySelector<HTMLButtonElement>('[data-bookmark-action="remove"]')!;
    const confirmBtn = document.querySelector<HTMLButtonElement>('[data-picker-action="confirm"]')!;
    fireEvent.pointerMove(removeBtn, { clientX: 40, clientY: 160 });
    expect(removeBtn.dataset.active).toBe('true');

    act(() => { confirmBtn.focus(); });
    expect(removeBtn.dataset.active).not.toBe('true');
    fireEvent.keyDown(window, { key: 'Enter' });
    expect(onConfirmFooter).toHaveBeenCalledWith(['g1', 'g2', 'g3']);

    first.unmount();

    const onConfirmClear = vi.fn();
    render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={['g1', 'g2']}
        portalTarget={document.body}
        t={t}
        onCancel={vi.fn()}
        onConfirm={onConfirmClear}
        onCreateGroup={vi.fn()}
      />,
    );

    act(() => { document.querySelector<HTMLButtonElement>('[data-bookmark-action="remove"]')!.focus(); });
    fireEvent.keyDown(window, { key: 'Enter' });
    expect(onConfirmClear).toHaveBeenCalledWith([]);
  });

  it('matches real CSS layout properties for multi-tag picker and row container', () => {
    const style = document.createElement('style');
    style.dataset.testCss = 'true';
    style.textContent = [
      readFileSync('src/styles.css', 'utf8'),
      readFileSync('src/clipboard/clipboard.css', 'utf8'),
    ].join('\n');
    document.head.appendChild(style);

    const row = document.createElement('span');
    row.className = 'clipboard-row-bookmarks';
    document.body.appendChild(row);
    const rowStyle = window.getComputedStyle(row);
    expect(rowStyle.display).toBe('inline-flex');
    expect(rowStyle.alignItems).toBe('center');
    expect(rowStyle.gap).toBe('2px');
    row.remove();

    render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={['g1', 'g2', 'g3']}
        portalTarget={document.body}
        t={t}
        onCancel={vi.fn()}
        onConfirm={vi.fn()}
      />,
    );
    const headerStyle = window.getComputedStyle(document.querySelector('.bookmark-picker-header')!);
    expect(headerStyle.display).toBe('flex');
    expect(headerStyle.alignItems).toBe('center');
    expect(headerStyle.justifyContent).toBe('space-between');

    const countStyle = window.getComputedStyle(document.querySelector('.bookmark-picker-count')!);
    expect(countStyle.fontSize).toBe('11px');

    const dimmedStyle = window.getComputedStyle(document.querySelector('[data-bookmark-id="g4"]')!);
    expect(dimmedStyle.opacity).toBe('0.42');
    expect(dimmedStyle.cursor).toBe('not-allowed');
  });
});
