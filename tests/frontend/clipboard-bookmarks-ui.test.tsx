// @vitest-environment jsdom
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { translator } from '../../src/shared/i18n';
import { bridge, calls, emit, mount } from './harness';
import {
  BOOKMARK_COLORS,
  DEFAULT_BOOKMARK_COLOR_ORDER,
  MAX_BOOKMARK_GROUPS,
  bookmarkCheckVar,
  bookmarkColorVar,
  nextDefaultBookmarkColor,
  normalizeBookmarkColorId,
  type BookmarkColorId,
  type BookmarkGroup,
} from '../../src/shared/bookmarks';
import type { ClipboardKind, ClipboardPage, ClipboardRecord } from '../../src/clipboard/useClipboard';
import { matchesKindFilter } from '../../src/clipboard/useClipboard';

let records: ClipboardRecord[];
let groups: BookmarkGroup[];

function queryPage(query = '', bookmarkId?: string, kind?: ClipboardKind): ClipboardPage {
  const ordered = [
    ...records.filter((r) => r.isPinned),
    ...records.filter((r) => !r.isPinned),
  ];
  const matches = ordered.filter(
    (r) => (!bookmarkId || (r.bookmarkIds ?? (r.bookmarkId ? [r.bookmarkId] : [])).includes(bookmarkId))
      && matchesKindFilter(r, kind)
      && r.text.toLowerCase().includes(query.toLowerCase()),
  );
  return { records: structuredClone(matches), cursor: null, hasMore: false, totalRecords: matches.length };
}

const row = (id: string) => document.querySelector<HTMLElement>(`.clipboard-panel [data-record-id="${id}"]`)!;
const rowButton = (id: string) => row(id).querySelector<HTMLButtonElement>('.history-row-select')!;
const filterTrigger = () => document.querySelector<HTMLButtonElement>('.clipboard-panel .history-filter-trigger')!;

describe('custom bookmark groups & multi-bookmark interactions', () => {
  beforeEach(() => {
    groups = [];
    bridge.snapshot.bookmarkGroups = [];
    records = [
      { id: 'rec-1', kind: 'text', text: 'Alpha snippet', date: '2026-12-01T12:00:00Z', isPinned: false, isFavorite: false, bookmarkId: null },
      { id: 'rec-2', kind: 'text', text: 'Beta snippet', date: '2026-12-01T11:00:00Z', isPinned: true, isFavorite: false, bookmarkId: null },
    ];
    const original = bridge.invoke.getMockImplementation()!;
    let rev = 0;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_query') {
        const req = args as { query?: string; bookmarkId?: string; kind?: ClipboardKind };
        const p = queryPage(req.query ?? '', req.bookmarkId, req.kind);
        return {
          page: { ...p, records: p.records.map((r) => ({ ...r, sourceAppId: null })), sources: {} },
          alternate: null,
        };
      }
      if (name === 'clipboard_record_detail') {
        const { recordId } = args as { recordId: string };
        const found = records.find((r) => r.id === recordId)!;
        return { ...found, sourceApp: null, width: null, height: null, size: null, characterCount: found.text.length, files: [] };
      }
      if (name === 'clipboard_record_update') {
        const { recordId, action, bookmarkId, bookmarkIds } = args as { recordId: string; action: string; bookmarkId?: string | null; bookmarkIds?: string[] };
        const target = records.find((r) => r.id === recordId)!;
        if (action === 'bookmark') {
          const nextIds = bookmarkIds ?? (bookmarkId ? [bookmarkId] : []);
          target.bookmarkIds = [...nextIds];
          target.bookmarkId = nextIds.at(-1) ?? null;
          target.isFavorite = nextIds.length > 0;
        }
        bridge.listeners.get('clipboard_changed')?.forEach((cb) => cb({ payload: { revision: ++rev, immediate: true } }));
        return;
      }
      if (name === 'bookmark_group_create') {
        const { name: groupName, color } = args as { name: string; color: BookmarkColorId };
        if (groups.length >= MAX_BOOKMARK_GROUPS) throw new Error('bookmark_limit_reached');
        if (groups.some((g) => g.name.trim().toLowerCase() === groupName.trim().toLowerCase())) {
          throw new Error('bookmark_name_duplicate');
        }
        if (groups.some((g) => g.color === color)) {
          throw new Error('bookmark_color_duplicate');
        }
        const created: BookmarkGroup = {
          id: `bm-${groups.length + 1}`,
          name: groupName.trim(),
          color,
          position: groups.length,
          createdAt: Date.now(),
        };
        groups = [...groups, created];
        bridge.snapshot.bookmarkGroups = groups;
        bridge.listeners.get('bookmark_groups_changed')?.forEach((cb) => cb({ payload: groups }));
        return created;
      }
      if (name === 'bookmark_group_update') {
        const { id, name: groupName, color } = args as { id: string; name: string; color: BookmarkColorId };
        groups = groups.map((g) => (g.id === id ? { ...g, name: groupName.trim(), color } : g));
        bridge.snapshot.bookmarkGroups = groups;
        bridge.listeners.get('bookmark_groups_changed')?.forEach((cb) => cb({ payload: groups }));
        return groups.find((g) => g.id === id);
      }
      if (name === 'bookmark_group_record_count') {
        const { id } = args as { id: string };
        return records.filter((r) => (r.bookmarkIds ?? (r.bookmarkId ? [r.bookmarkId] : [])).includes(id)).length;
      }
      if (name === 'bookmark_group_delete') {
        const { id, deleteRecords } = args as { id: string; deleteRecords: boolean };
        const hasTag = (r: ClipboardRecord) => (r.bookmarkIds ?? (r.bookmarkId ? [r.bookmarkId] : [])).includes(id);
        const matched = records.filter(hasTag).length;
        if (deleteRecords) {
          records = records.filter((r) => !hasTag(r));
        } else {
          records = records.map((r) => {
            if (!hasTag(r)) return r;
            const remaining = (r.bookmarkIds ?? (r.bookmarkId ? [r.bookmarkId] : [])).filter((bid) => bid !== id);
            return { ...r, bookmarkIds: remaining, bookmarkId: remaining.at(-1) ?? null, isFavorite: remaining.length > 0 };
          });
        }
        groups = groups.filter((g) => g.id !== id);
        bridge.snapshot.bookmarkGroups = groups;
        bridge.listeners.get('bookmark_groups_changed')?.forEach((cb) => cb({ payload: groups }));
        bridge.listeners.get('clipboard_changed')?.forEach((cb) => cb({ payload: { revision: ++rev, immediate: true } }));
        return { removed: matched };
      }
      return original(name, args);
    });
  });

  it('shows Bookmark action when 0 groups exist to create and auto-assign, shows + Add bookmark divider row, and hides Add when 7 groups exist', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('rec-1')).toBeTruthy());

    // 0 groups: context menu still shows Bookmark; clicking opens Add bookmark dialog and Cancel returns focus to the record.
    fireEvent.contextMenu(row('rec-1'));
    const bookmarkItem = screen.getByRole('menuitem', { name: 'Tag' });
    fireEvent.click(bookmarkItem);
    const fromMenuDialog = await screen.findByRole('dialog', { name: 'New Tag' });
    expect((within(fromMenuDialog).getByRole('textbox', { name: 'Name' }) as HTMLInputElement).value).toBe('Tag 1');
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'New Tag' })).toBeNull());
    expect(document.activeElement).toBe(rowButton('rec-1'));

    // 0 groups: ⌘D opens Add bookmark dialog and creating auto-assigns the triggering record.
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    const fromShortcutDialog = await screen.findByRole('dialog', { name: 'New Tag' });
    const shortcutName = within(fromShortcutDialog).getByRole('textbox', { name: 'Name' }) as HTMLInputElement;
    fireEvent.change(shortcutName, { target: { value: 'Quick' } });
    fireEvent.click(within(fromShortcutDialog).getAllByRole('radio')[2]); // amber
    await act(async () => {
      fireEvent.click(within(fromShortcutDialog).getByRole('button', { name: /Create/i }));
    });
    await waitFor(() => expect(calls('bookmark_group_create')).toHaveLength(1));
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'rec-1', action: 'bookmark', bookmarkIds: ['bm-1'] }));
    await waitFor(() => expect(row('rec-1').dataset.bookmarked).toBe('true'));
    expect(row('rec-1').querySelector<HTMLElement>('.clipboard-row-bookmark')?.style.getPropertyValue('--row-bookmark-color')).toBe('var(--bookmark-color-amber)');
    expect(document.activeElement).toBe(rowButton('rec-1'));

    // Filter dropdown shows bottom divider + Add bookmark row.
    fireEvent.click(filterTrigger());
    const listbox = screen.getByRole('listbox', { name: 'Filter records' });
    expect(listbox.querySelectorAll('[role=separator]').length).toBeGreaterThanOrEqual(2);
    expect(within(listbox).getByRole('option', { name: 'New Tag' }).dataset.filterOption).toBe('add-bookmark');
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });

    // Fill to MAX_BOOKMARK_GROUPS (5): + Add bookmark disappears.
    const fullGroups = Array.from({ length: MAX_BOOKMARK_GROUPS }, (_, i) => ({
      id: `bm-${i + 1}`,
      name: `Bookmark ${i + 1}`,
      color: BOOKMARK_COLORS[i].id,
      position: i,
      createdAt: i + 1,
    }));
    groups = fullGroups;
    await emit('bookmark_groups_changed', fullGroups);
    fireEvent.click(filterTrigger());
    const fullListbox = screen.getByRole('listbox', { name: 'Filter records' });
    expect(within(fullListbox).queryByRole('option', { name: 'New Tag' })).toBeNull();
    expect(fullListbox.querySelectorAll('[data-filter-option^="bookmark:"]')).toHaveLength(5);
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    expect(stylesCss).toMatch(/\.history-filter-popover\s+\.language-options\s*\{[^}]*max-height:\s*none;/);
  });

  it('creates bookmark groups with 10 colors enforcing unique colors, rejecting duplicate names, closing filter menu, and syncing zh-CN defaults', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('rec-1')).toBeTruthy());

    // Open Create dialog -> filter menu closes immediately; 10 colors, default name Tag 1.
    fireEvent.click(filterTrigger());
    fireEvent.click(screen.getByRole('option', { name: 'New Tag' }));
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    const dialog1 = await screen.findByRole('dialog', { name: 'New Tag' });
    expect(dialog1.querySelector('.bookmark-dialog-title [data-symbol="bookmark"]')).toBeTruthy();
    const fields = dialog1.querySelector('.bookmark-dialog-fields');
    expect(fields).toBeTruthy();
    expect(fields?.querySelectorAll('.bookmark-dialog-label')).toHaveLength(2);
    expect(fields?.querySelector('.bookmark-dialog-control')).toBeTruthy();
    expect(fields?.querySelector('.bookmark-swatch-grid')).toBeTruthy();
    expect(fields?.querySelector('.bookmark-dialog-actions')).toBeNull();
    expect(dialog1.querySelector('.bookmark-dialog-actions')).toBeTruthy();
    const nameInput = within(dialog1).getByRole('textbox', { name: 'Name' }) as HTMLInputElement;
    expect(nameInput.value).toBe('Tag 1');
    const swatches = within(dialog1).getAllByRole('radio');
    expect(swatches).toHaveLength(10);
    fireEvent.click(swatches[0]); // crimson
    // Also check Create submit via click cleanly; filter menu stays closed and focus returns to workspace.
    await act(async () => {
      fireEvent.click(within(dialog1).getByRole('button', { name: /Create/i }));
    });
    await waitFor(() => expect(calls('bookmark_group_create')).toHaveLength(1));
    expect(calls('bookmark_group_create').at(-1)?.[1]).toEqual({ name: 'Tag 1', color: 'crimson' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'New Tag' })).toBeNull());
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    // Wait for BookmarkGroupDialog unmount cleanup (`records_editor_set(open: false)`) to clear `inert` and restore focus.
    await waitFor(() => expect(document.activeElement).not.toBe(document.body));

    // Re-open filter menu for second Create dialog -> default Tag 2, rejects duplicate trimmed case-insensitive " tag 1 ", disables occupied color crimson.
    fireEvent.click(filterTrigger());
    const openListbox1 = screen.getByRole('listbox', { name: 'Filter records' });
    fireEvent.click(within(openListbox1).getByRole('option', { name: 'New Tag' }));
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    const dialog2 = await screen.findByRole('dialog', { name: 'New Tag' });
    const nameInput2 = within(dialog2).getByRole('textbox', { name: 'Name' }) as HTMLInputElement;
    expect(nameInput2.value).toBe('Tag 2');

    fireEvent.change(nameInput2, { target: { value: '  tag 1  ' } });
    expect(within(dialog2).getByRole('alert').textContent).toBe('A tag with this name already exists');
    expect((within(dialog2).getByRole('button', { name: /Create/i }) as HTMLButtonElement).disabled).toBe(true);

    fireEvent.change(nameInput2, { target: { value: 'Work' } });
    const occupiedCrimson = within(dialog2).getAllByRole('radio')[0] as HTMLButtonElement;
    expect(occupiedCrimson.disabled).toBe(true);
    expect(occupiedCrimson.dataset.occupied).toBe('true');
    fireEvent.click(within(dialog2).getByRole('button', { name: /Create/i }));
    await waitFor(() => expect(calls('bookmark_group_create')).toHaveLength(2));
    expect(calls('bookmark_group_create').at(-1)?.[1]).toEqual({ name: 'Work', color: 'azure' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'New Tag' })).toBeNull());
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();
    // Wait for BookmarkGroupDialog unmount cleanup (`records_editor_set(open: false)`) to clear `inert` and restore focus.
    await waitFor(() => expect(document.activeElement).not.toBe(document.body));

    // zh-CN locale defaults & copy (re-open menu after switching locale and click 新建标签).
    await emit('locale_changed', 'zh-CN');
    fireEvent.click(filterTrigger());
    fireEvent.click(await screen.findByRole('option', { name: '新建标签' }));
    const dialogZh = await screen.findByRole('dialog', { name: '新建标签' });
    const zhInput = within(dialogZh).getByRole('textbox', { name: '名称' }) as HTMLInputElement;
    expect(zhInput.value).toBe('标签1'); // Smallest unused 标签{n} index is 标签1.
  });

  it('keeps filter menu open across edit, 0-record delete, and confirmed/cancelled delete dialogs with neighbor focus', async () => {
    groups = [
      { id: 'bm-empty', name: 'EmptyTag', color: 'teal', position: 0, createdAt: 1 },
      { id: 'bm-full', name: 'FullTag', color: 'azure', position: 1, createdAt: 2 },
    ];
    bridge.snapshot.bookmarkGroups = groups;
    records[0].bookmarkId = 'bm-full';
    records[0].isFavorite = true;
    await mount('clipboard');
    await waitFor(() => expect(row('rec-1')).toBeTruthy());

    // 1. Shift+Tab opens group menu without any submenu; built-in categories ignore ←/→ and select only with ↵.
    rowButton('rec-1').focus();
    fireEvent.keyDown(rowButton('rec-1'), { key: 'Tab', code: 'Tab', shiftKey: true });
    await screen.findByRole('listbox', { name: 'Filter records' });
    expect(screen.queryByRole('menu')).toBeNull();
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown', code: 'ArrowDown' }); // Text
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowLeft', code: 'ArrowLeft' }); // built-in -> no-op
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight', code: 'ArrowRight' }); // built-in -> no-op
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    expect(filterTrigger().dataset.filter).toBe('all');
    fireEvent.keyDown(document.activeElement!, { key: 'Enter', code: 'Enter' }); // built-in -> switch to Text
    await waitFor(() => expect(filterTrigger().dataset.filter).toBe('text'));
    expect(screen.queryByRole('listbox', { name: 'Filter records' })).toBeNull();

    // 2. Open via Shift+Tab, navigate to EmptyTag, press → to edit bookmark; filter menu stays open after Save with focus on edited item.
    rowButton('rec-1').focus();
    fireEvent.keyDown(rowButton('rec-1'), { key: 'Tab', code: 'Tab', shiftKey: true });
    await screen.findByRole('listbox', { name: 'Filter records' });
    const emptyOption = document.querySelector<HTMLButtonElement>('.history-filter-popover [data-filter-option="bookmark:bm-empty"]')!;
    act(() => emptyOption.focus());
    expect(screen.queryByRole('menu')).toBeNull();
    fireEvent.keyDown(emptyOption, { key: 'ArrowRight', code: 'ArrowRight' });
    const editDialog = await screen.findByRole('dialog', { name: 'Edit Tag' });
    const editInput = within(editDialog).getByRole('textbox', { name: 'Name' }) as HTMLInputElement;
    fireEvent.change(editInput, { target: { value: 'EmptyRenamed' } });
    fireEvent.click(within(editDialog).getByRole('button', { name: /Save/i }));
    await waitFor(() => expect(calls('bookmark_group_update')).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Edit Tag' })).toBeNull());
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    expect(document.activeElement).toBe(document.querySelector('.history-filter-popover [data-filter-option="bookmark:bm-empty"]'));

    // 3. Delete group with 0 records via Backspace -> opens BookmarkDeleteDialog confirmation; confirming keeps menu open and focuses neighbor FullTag.
    const deleteCallsBeforeLeft = calls('bookmark_group_delete').length;
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowLeft', code: 'ArrowLeft' });
    expect(calls('bookmark_group_delete')).toHaveLength(deleteCallsBeforeLeft);
    fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace' });
    const emptyConfirm = await screen.findByRole('alertdialog', { name: 'Delete Tag?' });
    expect(emptyConfirm.textContent).toContain('no records');
    fireEvent.click(within(emptyConfirm).getByRole('button', { name: /Delete/i }));
    await waitFor(() => expect(calls('bookmark_group_delete').at(-1)?.[1]).toEqual({ id: 'bm-empty', deleteRecords: false }));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector('.history-filter-popover [data-filter-option="bookmark:bm-full"]')));

    // 4. Delete group with 1 record via inline delete icon button (left=edit, right=delete) -> Esc closes ONLY confirm dialog and keeps filter menu open on FullTag.
    const fullRowWrap = document.querySelector<HTMLElement>('.history-filter-popover [data-bookmark-row="bm-full"]')!;
    const inlineActions = [...fullRowWrap.querySelectorAll<HTMLButtonElement>('[data-bookmark-inline-action]')].map((el) => el.dataset.bookmarkInlineAction);
    expect(inlineActions).toEqual(['edit', 'delete']);
    fireEvent.click(fullRowWrap.querySelector<HTMLButtonElement>('[data-bookmark-inline-action="delete"]')!);
    const confirm1 = await screen.findByRole('alertdialog', { name: 'Delete Tag?' });
    expect(confirm1.querySelector('.clipboard-dialog-title-danger [data-symbol="trash"]')).toBeTruthy();
    expect(confirm1.textContent).toContain('1 record');
    expect(confirm1.textContent).toContain('It’ll be kept');
    const deleteButtons = confirm1.querySelectorAll('.bookmark-delete-actions button');
    expect(deleteButtons).toHaveLength(2);
    expect(document.activeElement).toBe(within(confirm1).getByRole('button', { name: /Delete/i }));
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    expect(clipboardCss).toMatch(/\.bookmark-delete-actions\s*\{[^}]*flex-wrap:\s*nowrap;/);
    const delCalls = calls('bookmark_group_delete').length;
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('bookmark_group_delete')).toHaveLength(delCalls);
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    expect(document.activeElement).toBe(document.querySelector('.history-filter-popover [data-filter-option="bookmark:bm-full"]'));

    // Smooth keyboard flow: Backspace opens alertdialog focused on Delete ↵; moving focus to Cancel + ↵ cancels without deleting, while direct ↵ confirms and keeps menu open on + New Tag.
    fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace' });
    const confirm2 = await screen.findByRole('alertdialog', { name: 'Delete Tag?' });
    expect(document.activeElement).toBe(within(confirm2).getByRole('button', { name: /Delete/i }));
    within(confirm2).getByRole('button', { name: /Cancel/i }).focus();
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('bookmark_group_delete')).toHaveLength(delCalls);
    fireEvent.keyDown(document.activeElement!, { key: 'Backspace', code: 'Backspace' });
    const confirm3 = await screen.findByRole('alertdialog', { name: 'Delete Tag?' });
    expect(document.activeElement).toBe(within(confirm3).getByRole('button', { name: /Delete/i }));
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('bookmark_group_delete').at(-1)?.[1]).toEqual({ id: 'bm-full', deleteRecords: false }));
    await waitFor(() => expect(row('rec-1').getAttribute('data-bookmarked')).toBeNull());
    expect(screen.getByRole('listbox', { name: 'Filter records' })).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector('.history-filter-popover [data-filter-option="add-bookmark"]')));
  });

  it('supports 1-group direct ⌘D toggle, 2+ group Manage Bookmark dialog with Remove option row, footer bookmark badge, and arrow cycling', async () => {
    groups = [{ id: 'bm-1', name: 'Work', color: 'emerald', position: 0, createdAt: 1 }];
    bridge.snapshot.bookmarkGroups = groups;
    await mount('clipboard');
    await waitFor(() => expect(row('rec-1')).toBeTruthy());

    // 1 group: ⌘D toggles directly and sets emerald color var on row icon.
    rowButton('rec-1').focus();
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    await waitFor(() => expect(row('rec-1').getAttribute('data-bookmarked')).toBe('true'));
    expect(row('rec-1').querySelector<HTMLElement>('.clipboard-row-bookmark')?.style.getPropertyValue('--row-bookmark-color')).toBe('var(--bookmark-color-emerald)');

    // Add second group: ⌘D opens Manage Bookmark dialog focusing current bookmark (Work), with trailing Remove bookmark option and 2 buttons (Cancel Esc, Confirm ↵).
    groups = [
      ...groups,
      { id: 'bm-2', name: 'Read', color: 'brown', position: 1, createdAt: 2 },
    ];
    bridge.snapshot.bookmarkGroups = groups;
    await emit('bookmark_groups_changed', groups);

    rowButton('rec-1').focus();
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    const picker = await screen.findByRole('dialog', { name: 'Choose Tags' });
    expect(picker.querySelector('.bookmark-dialog-title [data-symbol="bookmark"]')).toBeTruthy();
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    expect(clipboardCss).toMatch(/\.history-items:has\(>\s*\.history-empty\)\s*\{\s*position:\s*static;\s*\}/);
    expect(clipboardCss).not.toMatch(/\.bookmark-picker-list\s*\{[^}]*border:/);
    expect(clipboardCss).toMatch(/\.bookmark-picker-option:not\(\[data-active=true\]\):hover:not\(:disabled\)\s*\{\s*background:\s*transparent;\s*\}/);
    const activeOnOpen = picker.querySelectorAll('.bookmark-picker-option[data-active="true"]');
    expect(activeOnOpen).toHaveLength(1);
    expect((activeOnOpen[0] as HTMLElement).dataset.bookmarkId).toBe('bm-1');
    expect(picker.querySelectorAll('.bookmark-picker-actions button')).toHaveLength(2);
    expect(within(picker).getByRole('button', { name: 'Cancel' })).toBeTruthy();
    expect(within(picker).getByRole('button', { name: 'Confirm' })).toBeTruthy();
    const removeOpt = picker.querySelector<HTMLButtonElement>('[data-bookmark-action="remove"]')!;
    expect(removeOpt).toBeTruthy();
    expect(removeOpt.querySelector('.bookmark-picker-remove-icon svg')).toBeTruthy();
    expect(removeOpt.querySelector('[data-symbol="bookmark.slash"]')).toBeNull();

    // Pressing ↵ with unchanged selection closes without updating.
    const updatesBeforeConfirmSame = calls('clipboard_record_update').length;
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('clipboard_record_update')).toHaveLength(updatesBeforeConfirmSame);
    expect(row('rec-1').querySelector<HTMLElement>('.clipboard-row-bookmark')?.style.getPropertyValue('--row-bookmark-color')).toBe('var(--bookmark-color-emerald)');

    // Reopen dialog: ArrowDown moves highlight to Read, Space toggles it ON (multi-tag: Work + Read), ↵ commits both side-by-side.
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    const picker2 = await screen.findByRole('dialog', { name: 'Choose Tags' });
    fireEvent.keyDown(window, { key: 'ArrowDown', code: 'ArrowDown' });
    const activeAfterDown = picker2.querySelectorAll('.bookmark-picker-option[data-active="true"]');
    expect(activeAfterDown).toHaveLength(1);
    expect((activeAfterDown[0] as HTMLElement).dataset.bookmarkId).toBe('bm-2');
    fireEvent.keyDown(window, { key: ' ', code: 'Space' });
    expect(within(picker2).getByRole('button', { name: 'Confirm' })).toBeTruthy();
    expect(picker2.querySelector('.bookmark-picker-count')?.textContent).toBe('2/3');
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await waitFor(() => expect(row('rec-1').querySelectorAll('.clipboard-row-bookmark')).toHaveLength(2));
    const colorsOnRow = [...row('rec-1').querySelectorAll<HTMLElement>('.clipboard-row-bookmark')].map((el) => el.style.getPropertyValue('--row-bookmark-color'));
    expect(colorsOnRow).toEqual(['var(--bookmark-color-emerald)', 'var(--bookmark-color-brown)']);

    // Reopen dialog on rec-1 (now Work + Read) in zh-CN: title is 选择标签, trailing option is 清除全部标签, context menu is 标签.
    await emit('locale_changed', 'zh-CN');
    fireEvent.contextMenu(row('rec-1'));
    expect(screen.getByRole('menuitem', { name: '标签' })).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape', code: 'Escape' });
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    const picker3 = await screen.findByRole('dialog', { name: '选择标签' });
    expect((picker3.querySelector('.bookmark-picker-option[data-active="true"]') as HTMLElement).dataset.bookmarkId).toBe('bm-2');
    expect(within(picker3).getByRole('button', { name: '确定' })).toBeTruthy();
    expect(within(picker3).getByRole('option', { name: '清除全部标签' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'ArrowDown', code: 'ArrowDown' });
    expect((picker3.querySelector('.bookmark-picker-option[data-active="true"]') as HTMLElement).dataset.bookmarkAction).toBe('create');
    fireEvent.keyDown(window, { key: 'ArrowDown', code: 'ArrowDown' });
    expect((picker3.querySelector('.bookmark-picker-option[data-active="true"]') as HTMLElement).dataset.bookmarkAction).toBe('remove');
    const zhRemoveBtn = within(picker3).getByRole('button', { name: '确定' });
    expect(zhRemoveBtn.classList.contains('clipboard-delete-confirm-action')).toBe(false);
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await waitFor(() => expect(row('rec-1').getAttribute('data-bookmarked')).toBeNull());
    await emit('locale_changed', 'en');

    // Reopen dialog on now-unassigned rec-1: focuses first tag (bm-1), Remove Tag option is hidden, Esc cancels.
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    const picker4 = await screen.findByRole('dialog', { name: 'Choose Tags' });
    expect((picker4.querySelector('.bookmark-picker-option[data-active="true"]') as HTMLElement).dataset.bookmarkId).toBe('bm-1');
    expect(picker4.querySelector('[data-bookmark-action="remove"]')).toBeNull();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    // Filter cycling with ←/→ includes built-in kinds and bookmark groups, syncs trigger color, and displays centered badge in footer for both built-in kinds and tags (leaving All blank).
    const builtInFooterCases: Record<'text' | 'image' | 'files' | 'link' | 'email' | 'color', { label: string; symbol?: string; svg?: boolean }> = {
      text: { label: 'Text', svg: true },
      image: { label: 'Images', symbol: 'image' },
      files: { label: 'Files', symbol: 'files' },
      link: { label: 'Links', svg: true },
      email: { label: 'Emails', svg: true },
      color: { label: 'Colors', svg: true },
    };
    rowButton('rec-1').focus();
    expect(document.querySelector('.history-footer-bookmark')).toBeNull();
    for (const expected of ['text', 'image', 'files', 'link', 'email', 'color', 'bookmark:bm-1', 'bookmark:bm-2', 'all'] as const) {
      fireEvent.keyDown(document.activeElement ?? rowButton('rec-1'), { key: 'ArrowRight', code: 'ArrowRight' });
      await waitFor(() => expect(filterTrigger().dataset.filter).toBe(expected));
      if (expected === 'all') {
        expect(document.querySelector('.history-footer-bookmark')).toBeNull();
      } else if (expected === 'bookmark:bm-1' || expected === 'bookmark:bm-2') {
        const badge = document.querySelector<HTMLElement>('.history-footer-bookmark')!;
        expect(badge).toBeTruthy();
        const isFirst = expected === 'bookmark:bm-1';
        const expectedColor = isFirst ? 'var(--bookmark-color-emerald)' : 'var(--bookmark-color-brown)';
        if (!isFirst) {
          expect(filterTrigger().style.getPropertyValue('--action-bookmark-color')).toBe(expectedColor);
        }
        expect(badge.dataset.bookmarkId).toBe(isFirst ? 'bm-1' : 'bm-2');
        expect(badge.dataset.filterKind).toBeUndefined();
        expect(badge.textContent).toBe(isFirst ? 'Work' : 'Read');
        expect(badge.querySelector<HTMLElement>('.history-footer-bookmark-icon')?.style.color).toBe(expectedColor);
      } else {
        const spec = builtInFooterCases[expected];
        const badge = document.querySelector<HTMLElement>('.history-footer-bookmark')!;
        expect(badge).toBeTruthy();
        expect(badge.dataset.filterKind).toBe(expected);
        expect(badge.dataset.bookmarkId).toBeUndefined();
        expect(badge.textContent).toBe(spec.label);
        const icon = badge.querySelector<HTMLElement>('.history-footer-bookmark-icon')!;
        expect(icon.style.color).toBe('');
        if (spec.svg) {
          expect(icon.querySelector('svg.history-filter-svg')).toBeTruthy();
        } else {
          expect(icon.querySelector(`.history-symbol[data-symbol="${spec.symbol}"]`)).toBeTruthy();
        }
      }
    }

    // Real-CSS getComputedStyle check for built-in kind footer badge & SVG sizing.
    const stylesCssText = readFileSync('src/styles.css', 'utf8');
    const styleTag = document.createElement('style');
    styleTag.textContent = stylesCssText;
    document.head.appendChild(styleTag);
    try {
      fireEvent.keyDown(document.activeElement ?? rowButton('rec-1'), { key: 'ArrowRight', code: 'ArrowRight' });
      await waitFor(() => expect(filterTrigger().dataset.filter).toBe('text'));
      const badge = document.querySelector<HTMLElement>('.history-footer-bookmark')!;
      const svg = badge.querySelector<SVGElement>('svg.history-filter-svg')!;
      const badgeStyle = window.getComputedStyle(badge);
      const svgStyle = window.getComputedStyle(svg);
      expect(badgeStyle.position).toBe('absolute');
      expect(badgeStyle.display).toBe('flex');
      expect(badgeStyle.alignItems).toBe('center');
      expect(badgeStyle.columnGap || badgeStyle.gap).toBe('4px');
      expect(badgeStyle.fontSize).toBe('11px');
      expect(badgeStyle.lineHeight).toBe('16px');
      expect(svgStyle.width).toBe('12px');
      expect(svgStyle.height).toBe('12px');
      expect(svgStyle.strokeWidth).toBe('1.65');
    } finally {
      styleTag.remove();
    }
  });

  it('submits BookmarkGroupDialog on Enter from color swatch, handles emoji/control chars, ignores orphan legacy favorites, and avoids duplicate queries on active group delete', async () => {
    // Legacy orphan record: isFavorite=true with bookmarkId=null must NEVER render as bookmarked even after a group exists.
    records = [
      { id: 'legacy-orphan', kind: 'text', text: 'Legacy orphan', date: '2026-12-01T12:00:00Z', isPinned: false, isFavorite: true, bookmarkId: null },
      { id: 'rec-2', kind: 'text', text: 'Normal item', date: '2026-12-01T11:00:00Z', isPinned: false, isFavorite: false, bookmarkId: null },
    ];
    await mount('clipboard');
    await waitFor(() => expect(row('legacy-orphan')).toBeTruthy());
    expect(row('legacy-orphan').getAttribute('data-bookmarked')).toBeNull();

    // Create dialog: supports 24 emoji (48 UTF-16 code units), shows inline error at 25 chars, strips pasted tabs, and submits via Enter on a focused color swatch.
    fireEvent.click(filterTrigger());
    fireEvent.click(screen.getByRole('option', { name: 'New Tag' }));
    const dialog = await screen.findByRole('dialog', { name: 'New Tag' });
    const input = within(dialog).getByRole('textbox', { name: 'Name' }) as HTMLInputElement;
    expect(input.getAttribute('maxlength')).toBeNull();

    fireEvent.change(input, { target: { value: '📌'.repeat(25) } });
    expect(within(dialog).getByRole('alert').textContent).toBe('Name must be at most 24 characters');
    expect((within(dialog).getByRole('button', { name: /Create/i }) as HTMLButtonElement).disabled).toBe(true);

    fireEvent.change(input, { target: { value: '📌\tWork' } });
    expect(input.value).toBe('📌Work');
    expect(within(dialog).queryByRole('alert')).toBeNull();

    const swatches = within(dialog).getAllByRole('radio');
    swatches[3].focus(); // emerald
    fireEvent.click(swatches[3]);
    await act(async () => {
      fireEvent.keyDown(swatches[3], { key: 'Enter', code: 'Enter' });
    });
    await waitFor(() => expect(calls('bookmark_group_create')).toHaveLength(1));
    expect(calls('bookmark_group_create').at(-1)?.[1]).toEqual({ name: '📌Work', color: 'emerald' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'New Tag' })).toBeNull());

    // Orphan record stays unbookmarked even now that 1 group exists.
    expect(row('legacy-orphan').getAttribute('data-bookmarked')).toBeNull();
    fireEvent.contextMenu(row('legacy-orphan'));
    expect(screen.getByRole('menuitem', { name: 'Tag' }).classList.contains('record-favorite')).toBe(false);
    fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape', code: 'Escape' });

    // Switch into the new bookmark group and delete it: no redundant extra clipboard_query from duplicate invalidation.
    fireEvent.click(filterTrigger());
    fireEvent.click(screen.getByRole('option', { name: '📌Work' }));
    await waitFor(() => expect(filterTrigger().dataset.filter).toBe('bookmark:bm-1'));

    fireEvent.click(filterTrigger());
    const queriesBeforeDelete = calls('clipboard_query').length;
    const bmRow = document.querySelector<HTMLElement>('.history-filter-popover [data-bookmark-row="bm-1"]')!;
    fireEvent.click(bmRow.querySelector<HTMLButtonElement>('[data-bookmark-inline-action="delete"]')!);
    const confirmDel = await screen.findByRole('alertdialog', { name: 'Delete Tag?' });
    fireEvent.click(within(confirmDel).getByRole('button', { name: /Delete/i }));
    await waitFor(() => expect(calls('bookmark_group_delete')).toHaveLength(1));
    await waitFor(() => expect(filterTrigger().dataset.filter).toBe('all'));
    // Wait a tick and verify at most 2 queries (never 3 redundant round-trips).
    await act(async () => {});
    expect(calls('clipboard_query').length - queriesBeforeDelete).toBeLessThanOrEqual(2);

    // Visual & contrast CSS invariants from UI/UX review.
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    expect(stylesCss).toMatch(/--bookmark-color-amber:\s*#B28500;/);
    expect(stylesCss).toMatch(/--bookmark-color-brown:\s*#8A4F24;/);
    expect(stylesCss).toMatch(/--bookmark-color-slate:\s*#686D76;/);
    expect(stylesCss).toMatch(/\.history-footer-bookmark\s*\{[^}]*max-width:\s*calc\(100% - 196px\);/);
    expect(stylesCss).not.toMatch(/\.history-filter-bookmark-row:hover\s*>\s*button\[role=option\]\s*\{[^}]*padding-right:\s*46px/);
    expect(clipboardCss).toMatch(/\.bookmark-swatch-check\s*\{[^}]*color:\s*var\(--swatch-check,\s*#fff\);/);
    expect(clipboardCss).toMatch(/\.clipboard-panel\.history-panel\[inert\]\s*\{\s*opacity:\s*0\.55;\s*\}/);
  });

  it('uses high-contrast default color jump order, maps legacy olive/indigo semantically, and maintains distinct non-pastel tokens', () => {
    expect(BOOKMARK_COLORS.map((c) => c.id)).toEqual([
      'crimson', 'coral', 'amber', 'emerald', 'teal', 'azure', 'violet', 'magenta', 'brown', 'slate',
    ]);
    // Auto-assigned defaults jump across maximally distinct hues instead of adjacent red -> orange -> yellow.
    const assigned: BookmarkColorId[] = [];
    let current: BookmarkGroup[] = [];
    for (let i = 0; i < DEFAULT_BOOKMARK_COLOR_ORDER.length; i += 1) {
      const picked = nextDefaultBookmarkColor(current);
      assigned.push(picked);
      current = [...current, { id: `g-${i}`, name: `G${i}`, color: picked, position: i, createdAt: i }];
    }
    expect(assigned).toEqual([...DEFAULT_BOOKMARK_COLOR_ORDER]);
    expect(assigned.slice(0, 4)).toEqual(['azure', 'crimson', 'emerald', 'amber']);

    // Legacy olive/indigo map semantically to emerald/azure rather than amber fallback.
    expect(normalizeBookmarkColorId('olive')).toBe('emerald');
    expect(normalizeBookmarkColorId('indigo')).toBe('azure');
    expect(normalizeBookmarkColorId('unknown')).toBe('amber');
    expect(bookmarkColorVar('olive')).toBe('var(--bookmark-color-emerald)');
    expect(bookmarkColorVar('indigo')).toBe('var(--bookmark-color-azure)');
    expect(bookmarkCheckVar('violet')).toBe('var(--bookmark-check-violet)');

    // Every swatch has explicit light & dark color and check tokens defined in styles.css.
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    for (const option of BOOKMARK_COLORS) {
      const colorMatches = stylesCss.match(new RegExp(`--bookmark-color-${option.id}:\\s*#[0-9A-Fa-f]{6};`, 'g')) ?? [];
      const checkMatches = stylesCss.match(new RegExp(`--bookmark-check-${option.id}:\\s*#[0-9A-Fa-f]{6};`, 'g')) ?? [];
      expect(colorMatches).toHaveLength(3); // :root, [data-appearance="dark"], prefers-color-scheme: dark
      expect(checkMatches).toHaveLength(3);
    }
  });

  it('supports container Enter submit and Cancel Enter dismiss in BookmarkGroupDialog', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('rec-1')).toBeTruthy());

    // Open New Tag via ⌘D (0 groups).
    rowButton('rec-1').focus();
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    const dialog = await screen.findByRole('dialog', { name: 'New Tag' });
    const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });

    // Focusing Cancel and pressing Enter dismisses without creating.
    cancelBtn.focus();
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('bookmark_group_create')).toHaveLength(0);

    // Reopen and move focus to dialog container itself: pressing Enter submits cleanly.
    rowButton('rec-1').focus();
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    const dialog2 = await screen.findByRole('dialog', { name: 'New Tag' });
    dialog2.focus();
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('bookmark_group_create')).toHaveLength(1));
  });

  it('keeps BookmarkDeleteDialog open with alert on delete error and keeps picker confirm label stable as Confirm in EN', async () => {
    groups = [
      { id: 'bm-1', name: 'Work', color: 'emerald', position: 0, createdAt: 1 },
      { id: 'bm-2', name: 'Read', color: 'azure', position: 1, createdAt: 2 },
    ];
    bridge.snapshot.bookmarkGroups = groups;
    records[0].bookmarkId = 'bm-1';
    records[0].isFavorite = true;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'bookmark_group_delete') throw new Error('storage_unavailable');
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(row('rec-1')).toBeTruthy());

    // Picker confirm keeps fixed Confirm label across all options and stays neutral when Remove Tag is active.
    rowButton('rec-1').focus();
    fireEvent.keyDown(rowButton('rec-1'), { key: 'd', code: 'KeyD', metaKey: true });
    const picker = await screen.findByRole('dialog', { name: 'Choose Tags' });
    expect(within(picker).getByRole('button', { name: 'Confirm' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'End', code: 'End' });
    expect(within(picker).getByRole('button', { name: 'Confirm' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'ArrowUp', code: 'ArrowUp' });
    const removeConfirmBtn = within(picker).getByRole('button', { name: 'Confirm' });
    expect(removeConfirmBtn.classList.contains('clipboard-delete-confirm-action')).toBe(false);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    // Failed bookmark_group_delete keeps BookmarkDeleteDialog open with role="alert".
    fireEvent.click(filterTrigger());
    const bmRow = document.querySelector<HTMLElement>('.history-filter-popover [data-bookmark-row="bm-1"]')!;
    fireEvent.pointerMove(bmRow, { buttons: 0, clientX: 20, clientY: 20 });
    expect(document.documentElement.dataset.hoverInactive).toBeUndefined();
    fireEvent.click(bmRow.querySelector<HTMLButtonElement>('[data-bookmark-inline-action="delete"]')!);
    const delDialog = await screen.findByRole('alertdialog', { name: 'Delete Tag?' });
    fireEvent.click(within(delDialog).getByRole('button', { name: /Delete/i }));
    await waitFor(() => expect(within(delDialog).getByRole('alert').textContent).toBe('Action failed'));
    expect(screen.getByRole('alertdialog', { name: 'Delete Tag?' })).toBeTruthy();

    // Canceling BookmarkDeleteDialog (filterSuspended -> false) suppresses stale hover on inline actions.
    fireEvent.click(within(delDialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(document.documentElement.dataset.hoverInactive).toBe('true');

    // Empty-count BookmarkDeleteDialog uses empty copy with red trash icon.
    const { BookmarkDeleteDialog } = await import('../../src/clipboard/BookmarkDeleteDialog');
    const emptyDialogView = render(
      <BookmarkDeleteDialog
        group={{ id: 'bm-empty', name: 'EmptyTag', color: 'emerald', position: 0, createdAt: 1 }}
        count={0}
        t={translator('en')}
        onCancel={() => {}}
        onConfirm={() => {}}
      />,
    );
    const emptyAlert = screen.getByRole('alertdialog', { name: 'Delete Tag?' });
    expect(emptyAlert.querySelector('.clipboard-dialog-title-danger [data-symbol="trash"]')).toBeTruthy();
    expect(emptyAlert.textContent).toContain('Tag "EmptyTag" has no records.');
    expect(emptyAlert.textContent).toContain('This cannot be undone.');
    emptyDialogView.unmount();
  });
});
