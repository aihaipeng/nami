// @vitest-environment jsdom
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
import { act, cleanup, fireEvent, render } from '@testing-library/react';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { ClipboardClearDialog, clearHistoryDescription, type ClipboardClearPreview } from './ClipboardClearDialog';
import { BookmarkPickerDialog } from './BookmarkPickerDialog';
import { ClipboardDeleteConfirm } from './ClipboardDeleteConfirm';
import { SettingsDialog } from '../settings/SettingsDialog';
import { MAX_BOOKMARK_GROUPS, type BookmarkGroup } from '../shared/bookmarks';
import { RecordToolbar } from '../shared/RecordToolbar';
import { HistoryFooter } from '../shared/HistoryFooter';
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

  it('formats clear descriptions without dynamic item counts', () => {
    const en = translator('en');
    const zh = translator('zh-CN');

    expect(clearHistoryDescription(en, { total: 0, ordinary: 0, protectedCount: 0, token: 'a'.repeat(64) }))
      .toBe('No clipboard history to clear');
    expect(clearHistoryDescription(zh, { total: 0, ordinary: 0, protectedCount: 0, token: 'a'.repeat(64) }))
      .toBe('当前没有可清除的历史记录');

    for (const preview of [
      { total: 1, ordinary: 1, protectedCount: 0, token: 'a'.repeat(64) },
      { total: 5, ordinary: 5, protectedCount: 0, token: 'a'.repeat(64) },
      { total: 3, ordinary: 0, protectedCount: 3, token: 'a'.repeat(64) },
      { total: 515, ordinary: 460, protectedCount: 55, token: 'a'.repeat(64) },
    ]) {
      expect(clearHistoryDescription(en, preview))
        .toBe('This cannot be undone. Clear ordinary records (keeping tagged and pinned ones), or clear all.');
      expect(clearHistoryDescription(zh, preview))
        .toBe('清除后无法恢复。可选择清除普通记录（保留标签与置顶），或清除全部。');
    }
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
    expect(clipboardCss).not.toContain('box-shadow: 0 0 0 2px hsl(var(--popover)), 0 0 0 3.5px hsl(var(--selection) / .65)');
    expect(clipboardCss).toContain('.clipboard-editor-actions button:focus-visible { background: hsl(var(--foreground) / .18); }');
  });
});

describe('RecordToolbar and HistoryFooter action placement', () => {
  it('removes Clear History from RecordToolbar and places Clear History, Shortcuts, and Settings in Option A order in HistoryFooter', () => {
    const onClear = vi.fn();
    const command = vi.fn(async () => {});
    const searchRef = { current: null };
    const macSnapshot = {
      ...initialSnapshot,
      capabilities: { ...initialSnapshot.capabilities, platform: 'macos' as const, primaryModifier: 'meta' as const },
      translationPreferences: {
        ...initialSnapshot.translationPreferences,
        shortcuts: {
          ...initialSnapshot.translationPreferences.shortcuts,
          openSettings: { code: 'Comma', modifiers: ['meta'] as ['meta'] },
        },
      },
    };

    const toolbarView = render(
      <RecordToolbar
        t={translator('en')}
        snapshot={macSnapshot}
        command={command}
        query=""
        onQuery={() => {}}
        search={searchRef}
        onFilterChange={() => {}}
      />,
    );
    const toolbarButtons = [...toolbarView.container.querySelectorAll<HTMLButtonElement>('.history-toolbar > button')];
    expect(toolbarButtons.map((button) => button.className)).toEqual([
      'icon-button history-filter-trigger',
      'icon-button history-pin',
      'icon-button records-details',
    ]);
    toolbarView.unmount();

    const style = document.createElement('style');
    style.textContent = readFileSync('src/styles.css', 'utf8');
    document.head.appendChild(style);
    try {
      const { container, rerender } = render(
        <>
          <div className="history-viewport" />
          <HistoryFooter
            t={translator('en')}
            snapshot={macSnapshot}
            command={command}
            native={true}
            active={true}
            search={searchRef}
            total={12}
            clipboard={true}
            onClearHistory={onClear}
            clearHistoryDisabled={false}
          />
        </>,
      );

      const actionGroup = container.querySelector<HTMLElement>('.history-footer-actions')!;
      const footerButtons = [...actionGroup.querySelectorAll<HTMLButtonElement>('button')];
      expect(footerButtons.map((button) => button.className)).toEqual([
        'icon-button history-clear',
        'icon-button history-shortcuts',
        'icon-button history-settings',
      ]);

      const clearButton = footerButtons[0]!;
      expect(clearButton.getAttribute('aria-label')).toBe('Clear History');
      expect(clearButton.getAttribute('aria-keyshortcuts')).toBe('Alt+Meta+Backspace');
      expect(clearButton.disabled).toBe(false);

      const settingsButton = footerButtons[2]!;
      expect(settingsButton.getAttribute('aria-label')).toBe('Open Settings');
      expect(settingsButton.getAttribute('aria-keyshortcuts')).toBe('Meta+Comma');

      act(() => {
        fireEvent.click(clearButton);
        fireEvent.click(settingsButton);
      });
      expect(onClear).toHaveBeenCalledTimes(1);
      expect(command).toHaveBeenCalledWith('window_show', { target: 'settings' });

      const groupStyle = window.getComputedStyle(actionGroup);
      expect(groupStyle.display).toBe('flex');
      expect(groupStyle.alignItems).toBe('center');
      expect(groupStyle.gap).toBe('2px');
      expect(groupStyle.marginLeft).toBe('auto');

      const viewportStyle = window.getComputedStyle(container.querySelector<HTMLElement>('.history-viewport')!);
      const footerStyle = window.getComputedStyle(container.querySelector<HTMLElement>('.history-footer')!);
      expect(viewportStyle.bottom).toBe('32px');
      expect(footerStyle.bottom).toBe('4px');
      expect(footerStyle.height).toBe('24px');

      const settingsSvgStyle = window.getComputedStyle(settingsButton.querySelector('svg')!);
      expect(settingsSvgStyle.width).toBe('13px');
      expect(settingsSvgStyle.height).toBe('13px');
      expect(settingsSvgStyle.pointerEvents).toBe('none');

      const winSnapshot = {
        ...initialSnapshot,
        capabilities: { ...initialSnapshot.capabilities, platform: 'windows' as const, primaryModifier: 'control' as const },
      };
      rerender(
        <HistoryFooter
          t={translator('en')}
          snapshot={winSnapshot}
          command={command}
          native={true}
          active={true}
          search={searchRef}
          total={0}
          clipboard={true}
          onClearHistory={onClear}
          clearHistoryDisabled={true}
        />,
      );
      const updatedClear = container.querySelector<HTMLButtonElement>('.history-clear')!;
      expect(updatedClear.disabled).toBe(true);
      expect(updatedClear.getAttribute('aria-keyshortcuts')).toBe('Control+Alt+Backspace');
      const disabledClearStyle = window.getComputedStyle(updatedClear);
      expect(disabledClearStyle.opacity).toBe('0.38');
      expect(disabledClearStyle.cursor).toBe('default');

      const disabledShortcutsSnapshot = {
        ...macSnapshot,
        shortcutsDisabled: true,
      };
      rerender(
        <HistoryFooter
          t={translator('en')}
          snapshot={disabledShortcutsSnapshot}
          command={command}
          native={true}
          active={true}
          search={searchRef}
          total={5}
          clipboard={true}
          onClearHistory={onClear}
          clearHistoryDisabled={false}
        />,
      );
      const updatedClearDisabled = container.querySelector<HTMLButtonElement>('.history-clear')!;
      const updatedSettingsDisabled = container.querySelector<HTMLButtonElement>('.history-settings')!;
      expect(updatedClearDisabled.hasAttribute('aria-keyshortcuts')).toBe(false);
      expect(updatedSettingsDisabled.hasAttribute('aria-keyshortcuts')).toBe(false);
      command.mockClear();
      act(() => {
        fireEvent.click(updatedSettingsDisabled);
      });
      expect(command).toHaveBeenCalledWith('window_show', { target: 'settings' });
    } finally {
      style.remove();
    }
  });
});

describe('Unified popup card CSS and interaction invariants', () => {
  it('aligns BookmarkPickerDialog items to the 16px title baseline, centers its divider, and unifies SettingsDialog metrics', () => {
    expect(MAX_BOOKMARK_GROUPS).toBe(5);

    const style = document.createElement('style');
    const rootCss = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    style.textContent = `${rootCss}\n${clipboardCss}\n${settingsCss}`;
    document.head.appendChild(style);

    const groups: BookmarkGroup[] = [
      { id: 'b1', name: 'Work', color: 'azure', position: 0, createdAt: 1 },
      { id: 'b2', name: 'Notes', color: 'emerald', position: 1, createdAt: 2 },
    ];
    const onCancelPicker = vi.fn();
    render(
      <BookmarkPickerDialog
        groups={groups}
        currentBookmarkIds={['b1']}
        t={translator('zh-CN')}
        onCancel={onCancelPicker}
        onConfirm={() => {}}
      />,
    );

    const pickerList = document.querySelector<HTMLElement>('.bookmark-picker-list')!;
    const pickerOption = document.querySelector<HTMLElement>('.bookmark-picker-option')!;
    const pickerDivider = document.querySelector<HTMLElement>('.bookmark-picker-divider')!;
    const listStyle = window.getComputedStyle(pickerList);
    const optionStyle = window.getComputedStyle(pickerOption);
    const dividerStyle = window.getComputedStyle(pickerDivider);
    expect(listStyle.marginLeft || listStyle.marginInlineStart).toBe('-8px');
    expect(listStyle.marginRight || listStyle.marginInlineEnd).toBe('-8px');
    expect(optionStyle.paddingLeft).toBe('8px');
    expect(optionStyle.paddingRight).toBe('8px');
    expect(optionStyle.minHeight).toBe('29px');
    expect(dividerStyle.marginLeft).toBe('auto');
    expect(dividerStyle.marginRight).toBe('auto');

    // Verify dialog action buttons have no hover background transitions, context menu has no bare :hover, and settings popover uses 120ms animation.
    expect(clipboardCss).not.toMatch(/\.clipboard-delete-confirm-actions button,\s*\.clipboard-editor-actions button\s*\{[^}]*transition:/);
    expect(clipboardCss).not.toMatch(/\.bookmark-picker-option\s*\{[^}]*transition:/);
    expect(rootCss).not.toContain('.record-context-menu:not(:focus-within) button:hover');
    expect(settingsCss).not.toContain('settings-popover-in');
    expect(settingsCss).not.toContain('box-shadow: 0 0 0 2px hsl(var(--popover)), 0 0 0 3.5px hsl(var(--selection) / .65)');
    expect(settingsCss).toContain('animation: record-menu-in 120ms cubic-bezier(.2, .9, .3, 1);');

    cleanup();
    const onCloseSettings = vi.fn();
    const onConfirmSettings = vi.fn();
    render(
      <div className="settings-shell">
        <SettingsDialog
          title="清理书签记录？"
          description="将永久删除所选书签下的记录。"
          destructive
          icon={<span data-testid="settings-title-icon" />}
          onClose={onCloseSettings}
        >
          <div className="settings-dialog-actions">
            <button type="button" data-dialog-action="cancel" className="settings-action" onClick={onCloseSettings}>
              取消
            </button>
            <button type="button" data-dialog-action="confirm" className="settings-action clipboard-confirm-action" onClick={onConfirmSettings}>
              清理书签
            </button>
          </div>
        </SettingsDialog>
      </div>,
    );

    const settingsDialog = document.querySelector<HTMLDialogElement>('.settings-dialog')!;
    const settingsTitle = settingsDialog.querySelector<HTMLElement>('h3.bookmark-dialog-title')!;
    const settingsActions = settingsDialog.querySelector<HTMLElement>('.settings-dialog-actions')!;
    const settingsCancelBtn = settingsDialog.querySelector<HTMLButtonElement>('[data-dialog-action="cancel"]')!;
    const settingsConfirmBtn = settingsDialog.querySelector<HTMLButtonElement>('[data-dialog-action="confirm"]')!;

    const sDialogStyle = window.getComputedStyle(settingsDialog);
    const sTitleStyle = window.getComputedStyle(settingsTitle);
    const sActionsStyle = window.getComputedStyle(settingsActions);
    const sBtnStyle = window.getComputedStyle(settingsCancelBtn);

    expect(settingsDialog.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
    expect(sDialogStyle.paddingTop).toBe('14px');
    expect(sDialogStyle.paddingLeft).toBe('16px');
    expect(sDialogStyle.borderRadius).toBe('10px');
    expect(sTitleStyle.display).toBe('flex');
    expect(sTitleStyle.alignItems).toBe('center');
    expect(sTitleStyle.columnGap || sTitleStyle.gap).toBe('7px');
    expect(sTitleStyle.fontSize).toBe('13px');
    expect(sActionsStyle.marginTop).toBe('12px');
    expect(sActionsStyle.columnGap || sActionsStyle.gap).toBe('6px');
    expect(sBtnStyle.height).toBe('25px');
    expect(sBtnStyle.borderRadius).toBe('8px');
    expect(sBtnStyle.fontSize).toBe('12px');

    // ArrowLeft/ArrowRight switches focus between action buttons, and Enter activates a focused button.
    settingsCancelBtn.focus();
    fireEvent.keyDown(window, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(settingsConfirmBtn);
    fireEvent.keyDown(window, { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(settingsCancelBtn);
    settingsDialog.focus();
    fireEvent.keyDown(window, { key: 'Enter' });
    expect(onConfirmSettings).toHaveBeenCalledTimes(0);
    settingsConfirmBtn.focus();
    fireEvent.keyDown(window, { key: 'Enter' });
    // Note: jsdom does not synthesize click from keydown Enter on buttons; verify defaultPrevented is false so native activation runs.
    const enterEvent = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
    settingsConfirmBtn.dispatchEvent(enterEvent);
    expect(enterEvent.defaultPrevented).toBe(false);

    // Clicking outside SettingsDialog backdrop dismisses it.
    settingsDialog.getBoundingClientRect = () => ({
      left: 100, right: 468, top: 100, bottom: 280, width: 368, height: 180, x: 100, y: 100, toJSON: () => {},
    });
    fireEvent.pointerDown(settingsDialog, { button: 0, clientX: 20, clientY: 20 });
    expect(onCloseSettings).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onCloseSettings).toHaveBeenCalledTimes(2);

    // ArrowLeft/ArrowRight also switches focus in ClipboardDeleteConfirm.
    cleanup();
    render(
      <ClipboardDeleteConfirm
        t={translator('zh-CN')}
        description="该记录删除后无法恢复。"
        onCancel={() => {}}
        onConfirm={() => {}}
      />,
    );
    const delCancel = document.querySelector<HTMLButtonElement>('[data-delete-action="cancel"]')!;
    const delConfirm = document.querySelector<HTMLButtonElement>('[data-delete-action="confirm"]')!;
    expect(document.activeElement).toBe(delConfirm);
    fireEvent.keyDown(window, { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(delCancel);
    fireEvent.keyDown(window, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(delConfirm);
  });

  it('prevents English overflow/wrapping/truncation in clear dialog, confirm buttons, context menu, and footer', () => {
    const style = document.createElement('style');
    const rootCss = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    style.textContent = `${rootCss}\n${clipboardCss}`;
    document.head.appendChild(style);

    // 1. ClipboardClearDialog in English uses concise 'Clear Ordinary' and single-row sizing + narrow stack media query.
    render(
      <ClipboardClearDialog
        preview={{ total: 10, ordinary: 7, protectedCount: 3, token: 'a'.repeat(64) }}
        t={translator('en')}
        onCancel={() => {}}
        onConfirm={() => {}}
      />,
    );
    const clearDialog = document.querySelector<HTMLElement>('.clipboard-clear-dialog')!;
    const ordinaryButton = clearDialog.querySelector<HTMLButtonElement>('button[data-clear-action="ordinary"]')!;
    expect(ordinaryButton.childNodes[0]?.textContent).toBe('Clear Ordinary');
    expect(window.getComputedStyle(clearDialog).width).toBe('376px');
    expect(clipboardCss).toContain('.clipboard-clear-dialog { width: min(376px, calc(100vw - 20px)); }');
    const clearBtnStyle = window.getComputedStyle(ordinaryButton);
    expect(clearBtnStyle.paddingLeft).toBe('7px');
    expect(clearBtnStyle.paddingRight).toBe('7px');
    expect(clearBtnStyle.columnGap || clearBtnStyle.gap).toBe('4px');
    expect(clearBtnStyle.whiteSpace).toBe('nowrap');
    expect(clearBtnStyle.flexShrink).toBe('0');
    expect(clipboardCss).toContain('@media (max-width: 364px)');
    expect(clipboardCss).toContain('flex-direction: column-reverse');

    // 2. Shared confirm/editor buttons do not wrap or shrink.
    cleanup();
    render(
      <ClipboardDeleteConfirm
        t={translator('en')}
        description="This record cannot be recovered once deleted."
        onCancel={() => {}}
        onConfirm={() => {}}
      />,
    );
    const delBtnStyle = window.getComputedStyle(document.querySelector<HTMLButtonElement>('[data-delete-action="confirm"]')!);
    expect(delBtnStyle.whiteSpace).toBe('nowrap');
    expect(delBtnStyle.flexShrink).toBe('0');

    // 3. RecordMenu labels stay single-line with ellipsis instead of wrapping to 2 lines.
    cleanup();
    const menuWrap = document.createElement('div');
    menuWrap.className = 'record-context-menu record-context-menu-keys';
    const menuBtn = document.createElement('button');
    const menuLabel = document.createElement('span');
    menuLabel.className = 'record-menu-label';
    menuLabel.textContent = 'Switch Translation Service';
    menuBtn.appendChild(menuLabel);
    menuWrap.appendChild(menuBtn);
    document.body.appendChild(menuWrap);
    const menuLabelStyle = window.getComputedStyle(menuLabel);
    expect(menuLabelStyle.whiteSpace).toBe('nowrap');
    expect(menuLabelStyle.overflow).toBe('hidden');
    expect(menuLabelStyle.textOverflow).toBe('ellipsis');
    menuWrap.remove();

    // 4. HistoryFooter record count allows '10,000 records' when a bookmark/filter chip is shown.
    expect(rootCss).toContain('.history-footer:has(.history-footer-bookmark) .history-record-count { max-width: 82px; }');
  });
});
