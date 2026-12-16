// @vitest-environment jsdom
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
import { act, cleanup, fireEvent, render } from '@testing-library/react';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { ClipboardClearDialog, clearHistoryDescription, type ClipboardClearPreview } from './ClipboardClearDialog';
import { RecordToolbar } from '../shared/RecordToolbar';
import { clipboardClearHistoryBinding, isClipboardClearHistoryKey } from '../shared/clipboardShortcuts';
import { initialSnapshot } from '../shared/contracts';
import { translator } from '../shared/i18n';
import { keycapLabels } from '../shared/shortcuts';

beforeAll(() => {
  if (typeof HTMLDialogElement !== 'undefined') {
    if (!HTMLDialogElement.prototype.showModal) {
      HTMLDialogElement.prototype.showModal = function showModal() {
        this.setAttribute('open', '');
      };
    }
    if (!HTMLDialogElement.prototype.close) {
      HTMLDialogElement.prototype.close = function close() {
        this.removeAttribute('open');
      };
    }
  }
});

afterEach(() => {
  cleanup();
  document.head.innerHTML = '';
});

describe('clipboard clear history shortcut and copy', () => {
  it('formats and matches Option+Command+Backspace on macOS and Ctrl+Alt+Backspace elsewhere', () => {
    const en = translator('en');
    expect(keycapLabels(clipboardClearHistoryBinding('meta'), true, en)).toEqual(['⌥', '⌘', '⌫']);
    expect(keycapLabels(clipboardClearHistoryBinding('control'), false, en)).toEqual(['Ctrl', 'Alt', 'Backspace']);

    const macEvent = new KeyboardEvent('keydown', { key: 'Backspace', code: 'Backspace', metaKey: true, altKey: true });
    expect(isClipboardClearHistoryKey(macEvent, 'meta')).toBe(true);
    expect(isClipboardClearHistoryKey(macEvent, 'control')).toBe(false);

    const singleDeleteEvent = new KeyboardEvent('keydown', { key: 'Backspace', code: 'Backspace', metaKey: true });
    expect(isClipboardClearHistoryKey(singleDeleteEvent, 'meta')).toBe(false);

    const shiftedEvent = new KeyboardEvent('keydown', { key: 'Backspace', code: 'Backspace', metaKey: true, altKey: true, shiftKey: true });
    expect(isClipboardClearHistoryKey(shiftedEvent, 'meta')).toBe(false);

    const winEvent = new KeyboardEvent('keydown', { key: 'Backspace', code: 'Backspace', ctrlKey: true, altKey: true });
    expect(isClipboardClearHistoryKey(winEvent, 'control')).toBe(true);
    expect(isClipboardClearHistoryKey(winEvent, 'meta')).toBe(false);
  });

  it('formats clear descriptions across empty, ordinary-only, protected-only, and mixed states', () => {
    const en = translator('en');
    const zh = translator('zh-CN');

    expect(clearHistoryDescription(en, { total: 0, ordinary: 0, protectedCount: 0, token: 'a'.repeat(64) }))
      .toBe('No clipboard history to clear');
    expect(clearHistoryDescription(zh, { total: 0, ordinary: 0, protectedCount: 0, token: 'a'.repeat(64) }))
      .toBe('当前没有可清理的历史记录');

    expect(clearHistoryDescription(en, { total: 1, ordinary: 1, protectedCount: 0, token: 'a'.repeat(64) }))
      .toBe('1 history item. The system clipboard is kept.');
    expect(clearHistoryDescription(en, { total: 5, ordinary: 5, protectedCount: 0, token: 'a'.repeat(64) }))
      .toBe('5 history items. The system clipboard is kept.');

    expect(clearHistoryDescription(en, { total: 1, ordinary: 0, protectedCount: 1, token: 'a'.repeat(64) }))
      .toBe('1 pinned or bookmarked item; no ordinary items to clear. The system clipboard and bookmark groups are kept.');
    expect(clearHistoryDescription(en, { total: 3, ordinary: 0, protectedCount: 3, token: 'a'.repeat(64) }))
      .toBe('3 pinned or bookmarked items; no ordinary items to clear. The system clipboard and bookmark groups are kept.');

    expect(clearHistoryDescription(zh, { total: 12, ordinary: 9, protectedCount: 3, token: 'a'.repeat(64) }))
      .toBe('共 12 条历史记录，其中 3 条已置顶或加入书签。系统剪贴板与书签分组不受影响。');
  });
});

describe('ClipboardClearDialog', () => {
  const mixedPreview: ClipboardClearPreview = {
    total: 10,
    ordinary: 7,
    protectedCount: 3,
    token: 'f'.repeat(64),
  };

  it('renders transparent uniform actions with keycaps, supports Enter for ordinary and Cmd+Enter for Clear All', () => {
    const onConfirm = vi.fn();
    const onCancel = vi.fn();
    render(
      <ClipboardClearDialog
        preview={mixedPreview}
        primaryModifier="meta"
        t={translator('zh-CN')}
        onCancel={onCancel}
        onConfirm={onConfirm}
      />,
    );

    const dialog = document.querySelector<HTMLElement>('.clipboard-clear-dialog')!;
    const buttons = [...dialog.querySelectorAll<HTMLButtonElement>('.clipboard-delete-confirm-actions button')];
    expect(buttons.map((button) => button.dataset.clearAction)).toEqual(['cancel', 'all', 'ordinary']);
    const [cancelButton, allButton, ordinaryButton] = buttons;

    expect(document.activeElement).toBe(ordinaryButton);
    expect(allButton.hasAttribute('data-initial-focus')).toBe(false);
    expect(allButton.classList.contains('clipboard-delete-confirm-action')).toBe(true);
    expect(ordinaryButton.classList.contains('clipboard-dialog-primary')).toBe(false);

    expect([...cancelButton.querySelectorAll('kbd')].map((el) => el.textContent)).toEqual(['Esc']);
    expect([...allButton.querySelectorAll('kbd')].map((el) => el.textContent)).toEqual(['⌘', '↵']);
    expect([...ordinaryButton.querySelectorAll('kbd')].map((el) => el.textContent)).toEqual(['↵']);
    expect(allButton.getAttribute('aria-keyshortcuts')).toBe('Meta+Enter');
    expect(ordinaryButton.getAttribute('aria-keyshortcuts')).toBe('Enter');

    // Plain Enter confirms Keep Bookmarks & Pinned.
    fireEvent.keyDown(window, { key: 'Enter' });
    expect(onConfirm).toHaveBeenCalledTimes(1);
    expect(onConfirm).toHaveBeenLastCalledWith('ordinary');

    // Cmd+Enter directly confirms Clear All without changing focus.
    fireEvent.keyDown(window, { key: 'Enter', metaKey: true });
    expect(onConfirm).toHaveBeenCalledTimes(2);
    expect(onConfirm).toHaveBeenLastCalledWith('all');

    // Navigate explicitly with ArrowLeft to Clear All, then Cancel; Escape dismisses.
    fireEvent.keyDown(window, { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(allButton);
    fireEvent.keyDown(window, { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(cancelButton);
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it('disables Clear Ordinary when ordinary count is zero and focuses Cancel safely', () => {
    const onConfirm = vi.fn();
    const onCancel = vi.fn();
    render(
      <ClipboardClearDialog
        preview={{ total: 2, ordinary: 0, protectedCount: 2, token: 'e'.repeat(64) }}
        t={translator('en')}
        onCancel={onCancel}
        onConfirm={onConfirm}
      />,
    );

    const ordinaryButton = document.querySelector<HTMLButtonElement>('button[data-clear-action="ordinary"]')!;
    const allButton = document.querySelector<HTMLButtonElement>('button[data-clear-action="all"]')!;
    const cancelButton = document.querySelector<HTMLButtonElement>('button[data-clear-action="cancel"]')!;

    expect(ordinaryButton.disabled).toBe(true);
    expect(allButton.disabled).toBe(false);
    expect(document.activeElement).toBe(cancelButton);

    fireEvent.keyDown(window, { key: 'Enter' });
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onConfirm).not.toHaveBeenCalled();
  });

  it('preserves real CSS cascade for dialog title and standard horizontal action bar', () => {
    const style = document.createElement('style');
    const rootCss = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    style.textContent = `${rootCss}\n${clipboardCss}`;
    document.head.appendChild(style);

    render(
      <ClipboardClearDialog
        preview={mixedPreview}
        t={translator('zh-CN')}
        onCancel={() => {}}
        onConfirm={() => {}}
      />,
    );

    const title = document.querySelector<HTMLElement>('.clipboard-clear-dialog .bookmark-dialog-title')!;
    const actions = document.querySelector<HTMLElement>('.clipboard-clear-dialog .clipboard-delete-confirm-actions')!;
    const ordinaryButton = document.querySelector<HTMLButtonElement>('.clipboard-clear-dialog button[data-clear-action="ordinary"]')!;

    const titleStyle = window.getComputedStyle(title);
    expect(titleStyle.display).toBe('flex');
    expect(titleStyle.alignItems).toBe('center');
    expect(titleStyle.columnGap || titleStyle.gap).toBe('7px');
    expect(titleStyle.fontSize).toBe('13px');
    expect(titleStyle.lineHeight).toBe('17.55px');

    const actionsStyle = window.getComputedStyle(actions);
    expect(actionsStyle.display).toBe('flex');
    expect(actionsStyle.justifyContent).toBe('flex-end');
    expect(actionsStyle.flexWrap).toBe('wrap');
    expect(actionsStyle.columnGap || actionsStyle.gap).toBe('5px');
    expect(actionsStyle.marginTop).toBe('12px');

    const cancelButton = document.querySelector<HTMLButtonElement>('.clipboard-clear-dialog button[data-clear-action="cancel"]')!;
    const cancelStyle = window.getComputedStyle(cancelButton);
    const buttonStyle = window.getComputedStyle(ordinaryButton);
    expect(buttonStyle.height).toBe('25px');
    expect(buttonStyle.whiteSpace).toBe('nowrap');
    expect(buttonStyle.fontSize).toBe('12px');
    expect(buttonStyle.fontWeight).toBe(cancelStyle.fontWeight);
    expect(buttonStyle.lineHeight).toBe('12px');
    expect(clipboardCss).not.toContain('.clipboard-dialog-primary');
    expect(clipboardCss).not.toContain('.bookmark-dialog-primary');
    expect(clipboardCss).toContain('box-shadow: 0 0 0 2px hsl(var(--popover)), 0 0 0 3.5px hsl(var(--selection) / .65)');
  });
});

describe('RecordToolbar clear button placement', () => {
  it('places the clear button directly to the left of the pin button and wires click & disabled states', () => {
    const onClear = vi.fn();
    const searchRef = { current: null };
    const macSnapshot = {
      ...initialSnapshot,
      capabilities: { ...initialSnapshot.capabilities, platform: 'macos' as const, primaryModifier: 'meta' as const },
    };
    const { container, rerender } = render(
      <RecordToolbar
        t={translator('en')}
        snapshot={macSnapshot}
        command={vi.fn(async () => {})}
        query=""
        onQuery={() => {}}
        search={searchRef}
        onFilterChange={() => {}}
        onClearHistory={onClear}
        clearHistoryDisabled={false}
      />,
    );

    const toolbarButtons = [...container.querySelectorAll<HTMLButtonElement>('.history-toolbar > button')];
    expect(toolbarButtons.map((button) => button.className)).toEqual([
      'icon-button history-filter-trigger',
      'icon-button history-clear',
      'icon-button history-pin',
      'icon-button records-details',
    ]);

    const clearButton = toolbarButtons[1]!;
    expect(clearButton.getAttribute('aria-label')).toBe('Clear History');
    expect(clearButton.getAttribute('aria-keyshortcuts')).toBe('Alt+Meta+Backspace');
    expect(clearButton.disabled).toBe(false);

    act(() => {
      fireEvent.click(clearButton);
    });
    expect(onClear).toHaveBeenCalledTimes(1);

    const winSnapshot = {
      ...initialSnapshot,
      capabilities: { ...initialSnapshot.capabilities, platform: 'windows' as const, primaryModifier: 'control' as const },
    };
    rerender(
      <RecordToolbar
        t={translator('en')}
        snapshot={winSnapshot}
        command={vi.fn(async () => {})}
        query=""
        onQuery={() => {}}
        search={searchRef}
        onFilterChange={() => {}}
        onClearHistory={onClear}
        clearHistoryDisabled={true}
      />,
    );
    const updatedClear = container.querySelector<HTMLButtonElement>('.history-clear')!;
    expect(updatedClear.disabled).toBe(true);
    expect(updatedClear.getAttribute('aria-keyshortcuts')).toBe('Control+Alt+Backspace');
  });
});
