// @vitest-environment jsdom
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount } from './harness';
import { ClipboardReuseSettings } from '../../src/settings/ClipboardOptions';
import { defaultClipboardSearch } from '../../src/shared/clipboardSearch';
import { translator } from '../../src/shared/i18n';

describe('clipboard recording settings', () => {
  it('omits retired preview lines and clipboard-only controls under General while keeping Image Height in Clipboard', async () => {
    await mount('settings');
    expect(screen.queryByRole('button', { name: /^Translation Preview Lines:/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Clipboard Preview Lines:/ })).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'Image Height' })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Focus When Opening Records:/ })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(await screen.findByRole('textbox', { name: 'Image Height' })).toBeTruthy();
  });

  it('saves link previews toggle under Clipboard Display & Behavior without exposing third-party favicon providers', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let storedOptions = {
      excludedApps: [],
      ignoredPasteboardTypes: [],
      ignoredRegexps: [],
      ignoreSecrets: false,
      pasteAsPlainText: false,
      hoverPreviewEnabled: false,
      hoverPreviewDelayMs: 1000,
      linkPreviewEnabled: true,
      maxTextSizeMb: 4,
      maxImageSizeMb: 32,
    };
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return structuredClone(storedOptions);
      if (name === 'clipboard_link_preview_set') {
        const { enabled } = args as { enabled: boolean };
        storedOptions = { ...storedOptions, linkPreviewEnabled: enabled };
        return baseInvoke(name, args);
      }
      return baseInvoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));

    const linkToggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Link Previews' });
    expect(linkToggle.checked).toBe(true);
    expect(linkToggle.getAttribute('aria-description')).toContain('default link icon');
    expect(screen.queryByRole('button', { name: /Favicon Source/i })).toBeNull();

    // Automatic Paste Format and Auto-open Preview omit redundant subtitles.
    expect(screen.queryByText('Affects auto-pasted text only')).toBeNull();
    expect(screen.queryByText('Opens details automatically after hovering over a record')).toBeNull();

    fireEvent.click(linkToggle);
    await waitFor(() => expect(calls('clipboard_link_preview_set').at(-1)?.[1]).toEqual({ enabled: false }));
    expect(linkToggle.checked).toBe(false);

    await emit('locale_changed', 'zh-CN');
    const zhLinkToggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: '链接预览' });
    expect(zhLinkToggle.checked).toBe(false);
    expect(zhLinkToggle.getAttribute('aria-description')).toContain('默认链接图标');
  });

  it('saves the shared opening focus from Clipboard settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Focus When Opening Records: Record List' }));
    fireEvent.click(screen.getByRole('option', { name: 'Search Field' }));
    await screen.findByRole('button', { name: 'Focus When Opening Records: Search Field' });
    expect(calls('records_open_focus_set').at(-1)?.[1]).toEqual({ focus: 'search' });
  });

  it('restores only the shortcuts and enabled states in the selected group', async () => {
    const prefs = bridge.snapshot.translationPreferences;
    const records = bridge.snapshot.clipboardControls.shortcuts;
    bridge.snapshot.clipboardBinding = { code: 'KeyJ', modifiers: ['control', 'shift'] };
    bridge.snapshot.clipboardShortcutEnabled = false;
    prefs.shortcuts.openTranslation = { code: 'F8', modifiers: [] };
    prefs.shortcuts.focusSearch = { code: 'KeyJ', modifiers: ['alt'] };
    prefs.selectionEnabled = false;
    prefs.disabledShortcuts = ['openTranslation', 'focusSearch'];
    records.note = { binding: null, enabled: false };
    records.preview = { binding: null, enabled: false };
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const restore = (name: string) => within(screen.getByRole('region', { name })).getByRole<HTMLButtonElement>('button', { name: 'Restore Default Shortcuts' });

    fireEvent.click(restore('Window'));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Focus Input shortcut' }).textContent).toBe('⌘F');
      expect(restore('Record Actions').disabled).toBe(false);
    });
    expect(screen.getByRole('checkbox', { name: 'Focus Input' })).toHaveProperty('checked', true);
    expect(records.note).toEqual({ binding: null, enabled: false });
    expect(records.preview).toEqual({ binding: null, enabled: false });
    expect(prefs.selectionEnabled).toBe(false);
    expect(bridge.snapshot.clipboardShortcutEnabled).toBe(false);
    expect(prefs.disabledShortcuts).toEqual(['openTranslation']);

    fireEvent.click(restore('Record Actions'));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Preview shortcut' }).textContent).toBe('␣');
      expect(restore('Global').disabled).toBe(false);
    });
    expect(screen.getByRole('checkbox', { name: 'Add/Remove Note' })).toHaveProperty('checked', true);
    expect(records.note.binding?.code).toBe('KeyN');
    expect(records.preview).toEqual({ binding: { code: 'Space', modifiers: [] }, enabled: true });
    expect(prefs.selectionEnabled).toBe(false);
    expect(screen.getByRole('checkbox', { name: 'Open Translation' })).toHaveProperty('checked', false);

    fireEvent.click(restore('Global'));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Open Clipboard History shortcut' }).textContent).toBe('⌃`');
      expect(restore('Global').disabled).toBe(false);
    });
    expect(screen.getByRole('checkbox', { name: 'Open Clipboard History' })).toHaveProperty('checked', true);
    expect(screen.getByRole('checkbox', { name: 'Open Translation' })).toHaveProperty('checked', true);
    expect(screen.getByRole('checkbox', { name: 'Autofill Input' })).toHaveProperty('checked', true);
    expect(prefs.disabledShortcuts).toEqual([]);
  });

  it('shows the default Control and backquote shortcut', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect([...screen.getByRole('button', { name: 'Open Clipboard History shortcut' }).closest('.settings-shortcut-row')!.querySelectorAll('.keycaps kbd')].map((key) => key.textContent)).toEqual(['⌃', '`']);
  });

  it('uses text-only headings and plain action labels in clipboard, privacy, and storage settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    expect(await screen.findByRole('button', { name: 'Add App' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    expect(screen.getByRole('button', { name: 'Manual Cleanup' })).toBeTruthy();
  });

  it('groups global, window, and record shortcuts and keeps them out of the Clipboard settings page', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('heading', { level: 1, name: 'Shortcuts' })).toBeTruthy();
    expect(screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent)).toEqual(['Global', 'Window', 'Record Actions']);
    const rowTitle = (toggle: Element) => toggle.closest('.settings-shortcut-row')?.querySelector('.settings-field-content')?.textContent;
    const globalGroup = within(screen.getByRole('group', { name: 'Global' }));
    expect(globalGroup.getAllByRole<HTMLInputElement>('checkbox').map(rowTitle)).toEqual([
      'Open Clipboard History', 'Open Translation', 'Autofill Input',
    ]);
    expect(globalGroup.getAllByRole('checkbox').map((toggle) => toggle.closest('.settings-shortcut-row')?.querySelector('.keycaps')?.textContent)).toEqual([
      '⌃`', '⌘T', '⌘T',
    ]);
    const windowGroup = within(screen.getByRole('group', { name: 'Window' }));
    expect(windowGroup.getAllByRole<HTMLInputElement>('checkbox').map(rowTitle)).toEqual([
      'Focus Input', 'Pin / Unpin Window', 'Show Shortcuts', 'Open Settings',
    ]);
    expect(windowGroup.getAllByRole('checkbox').map((toggle) => toggle.closest('.settings-shortcut-row')?.querySelector('.keycaps')?.textContent)).toEqual([
      '⌘F', '⌘P', '⌘K', '⌘,',
    ]);
    for (const retired of ['Switch Group', 'Switch Record View', 'Open Translation History', 'Focus Record List', 'Navigate Up', 'Navigate Down', 'Previous Category', 'Next Category', 'Paste (Context Menu)', 'Copy Primary Translation', 'Copy Secondary Translation']) {
      expect(screen.queryByRole('checkbox', { name: retired })).toBeNull();
    }
    const recordGroup = within(screen.getByRole('group', { name: 'Record Actions' }));
    const recordOrder = [
      'Preview', 'Paste as Plain Text', 'Bookmark/Remove bookmark', 'Pin/Unpin', 'Add/Remove Note',
      'Translate', 'Open Link, Send Email or Locate File', 'Delete',
    ];
    expect(recordGroup.getAllByRole<HTMLInputElement>('checkbox').map(rowTitle)).toEqual(recordOrder);
    expect(recordGroup.getAllByRole('checkbox').map((toggle) => toggle.closest('.settings-shortcut-row')?.querySelector('.keycaps')?.textContent)).toEqual([
      '␣', '⌘↵', '⌘D', '⌥⌘P', '⌘N', '⌘T', '⌘O', '⌘⌫',
    ]);
    for (const name of recordOrder) {
      expect(recordGroup.getByRole('button', { name: `${name} shortcut` })).toBeTruthy();
      expect(recordGroup.getByRole<HTMLInputElement>('checkbox', { name }).checked).toBe(true);
    }
    expect(screen.queryByRole('group', { name: 'Translation' })).toBeNull();
    await emit('locale_changed', 'zh-CN');
    expect(screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent)).toEqual(['全局', '窗口', '记录操作']);
    expect(screen.getByRole('checkbox', { name: '打开翻译' })).toBeTruthy();
    await emit('locale_changed', 'en');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByRole('button', { name: 'Open Clipboard History shortcut' })).toBeNull();
  });

  it('rejects a record binding already used by a window action and preserves both', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const windowGroup = within(screen.getByRole('group', { name: 'Window' }));
    const search = windowGroup.getByRole('button', { name: 'Focus Input shortcut' });
    const preview = screen.getByRole('button', { name: 'Preview shortcut' });
    fireEvent.click(preview);
    fireEvent.keyDown(window, { key: 'f', code: 'KeyF', metaKey: true });
    const conflictDialog = await screen.findByRole('alertdialog');
    expect(conflictDialog.textContent).toContain('already assigned');
    fireEvent.click(within(conflictDialog).getByRole('button', { name: 'OK' }));
    expect(preview.textContent).toBe('␣');
    expect(search.textContent).toBe('⌘F');
    fireEvent.click(search);
    fireEvent.keyDown(window, { key: ' ', code: 'Space' });
    expect((await screen.findByRole('alertdialog')).textContent).toContain('already assigned');
    expect(search.textContent).toBe('⌘F');
  });

  it('switches the recorder between sections and releases capture on navigation', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const recordTranslate = within(screen.getByRole('group', { name: 'Record Actions' })).getByRole('button', { name: 'Translate shortcut' });
    const windowPin = within(screen.getByRole('group', { name: 'Window' })).getByRole('button', { name: 'Pin / Unpin Window shortcut' });
    await user.click(recordTranslate);
    expect(recordTranslate.getAttribute('aria-pressed')).toBe('true');
    await user.click(windowPin);
    expect(recordTranslate.getAttribute('aria-pressed')).toBe('false');
    expect(windowPin.getAttribute('aria-pressed')).toBe('true');
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(windowPin.textContent).toBe('⌘J'));
    expect(calls('clipboard_record_shortcut_set')).toHaveLength(0);
    expect(calls('translation_shortcut_set').at(-1)?.[1]).toEqual({ action: 'pin', binding: { code: 'KeyJ', modifiers: ['meta'] } });
    fireEvent.click(recordTranslate);
    expect(calls('translation_shortcut_capture').at(-1)?.[1]).toEqual({ active: true });
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(calls('translation_shortcut_capture').at(-1)?.[1]).toEqual({ active: false });
    fireEvent.keyDown(window, { key: 'k', code: 'KeyK', altKey: true });
    expect(calls('clipboard_record_shortcut_set')).toHaveLength(0);
  });

  it('describes both operations for note, favorite, and pin in Simplified Chinese', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    await emit('locale_changed', 'zh-CN');
    expect(screen.getAllByRole('button', { name: '恢复默认快捷键' })).toHaveLength(3);
    for (const name of ['备注/取消备注', '加入/移出书签', '置顶/取消置顶']) {
      expect(screen.getByRole('checkbox', { name })).toBeTruthy();
      expect(screen.getByRole('button', { name: `${name} 快捷键` })).toBeTruthy();
    }
  });

  it.each([['Preview', 'preview', '␣'], ['Add/Remove Note', 'note', '⌘N'], ['Translate', 'translate', '⌘T'], ['Bookmark/Remove bookmark', 'favorite', '⌘D'], ['Delete', 'delete', '⌘⌫'], ['Paste as Plain Text', 'pastePlain', '⌘↵']])(
    'edits %s while unchecked and scopes Record Actions restore to its own group', async (title, action, defaultKeys) => {
      const user = userEvent.setup(); await mount('settings');
      await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
      const group = within(screen.getByRole('group', { name: 'Record Actions' }));
      const recorder = group.getByRole('button', { name: `${title} shortcut` });
      const toggle = group.getByRole<HTMLInputElement>('checkbox', { name: title });
      await user.click(toggle);
      expect(calls('clipboard_record_shortcut_set').at(-1)?.[1]).toEqual({ action, enabled: false });
      await user.click(recorder);
      fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', altKey: true });
      await waitFor(() => expect(recorder.textContent).toBe('⌥J'));
      expect(toggle.checked).toBe(false);
      await user.click(within(screen.getByRole('region', { name: 'Record Actions' })).getByRole('button', { name: 'Restore Default Shortcuts' }));
      await waitFor(() => expect(recorder.textContent).toBe(defaultKeys));
      expect(toggle.checked).toBe(true);
    });

  it.each([[' ', 'Space', false, '␣'], ['F6', 'F6', false, 'F6'], ['J', 'KeyJ', true, '⇧J'], ['Tab', 'Tab', false, 'Tab'], ['Backspace', 'Backspace', false, '⌫']])('records %s in the preview recorder', async (key, code, shiftKey, label) => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const recorder = screen.getByRole('button', { name: 'Preview shortcut' });
    fireEvent.click(recorder);
    fireEvent.keyDown(window, { key, code, shiftKey });
    await waitFor(() => expect(recorder.textContent).toBe(label));
    expect(bridge.snapshot.clipboardControls.shortcuts.preview.binding).toEqual({ code, modifiers: shiftKey ? ['shift'] : [] });
  });

  it('cancels shortcut recording on bare Escape, rejects bare non-function global keys, and serializes capture release after save', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const openClipboard = screen.getByRole('button', { name: 'Open Clipboard History shortcut' });
    fireEvent.click(openClipboard);
    expect(openClipboard.getAttribute('aria-pressed')).toBe('true');

    // Bare Escape cancels recording without saving or hijacking global Escape.
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(openClipboard.getAttribute('aria-pressed')).toBe('false'));
    expect(calls('clipboard_shortcut_set')).toHaveLength(0);
    expect(calls('translation_shortcut_capture').at(-1)?.[1]).toEqual({ active: false });

    // Bare character key is rejected for global shortcut with explicit error dialog.
    fireEvent.click(openClipboard);
    fireEvent.keyDown(window, { key: 'a', code: 'KeyA' });
    expect((await screen.findByRole('alertdialog')).textContent).toContain('Global shortcuts require a modifier or function key.');
    fireEvent.click(screen.getByRole('button', { name: 'OK' }));

    // Capture release waits for the shortcut save promise to settle before re-enabling globals.
    const defaultInvoke = bridge.invoke.getMockImplementation()!;
    let releaseSave!: () => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_shortcut_set') {
        return new Promise((resolve) => {
          releaseSave = () => resolve(defaultInvoke(name, args));
        });
      }
      return defaultInvoke(name, args);
    });
    bridge.invoke.mockClear();
    fireEvent.click(openClipboard);
    expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }]);
    fireEvent.keyDown(window, { key: 'l', code: 'KeyL', altKey: true });
    await waitFor(() => expect(calls('clipboard_shortcut_set')).toHaveLength(1));
    expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }]);
    await act(async () => { releaseSave(); });
    await waitFor(() => expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }, { active: false }]));
  });

  it('waits for a main key during shortcut capture and omits the manual key picker', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const recorder = screen.getByRole('button', { name: 'Add/Remove Note shortcut' });
    fireEvent.click(recorder);
    expect(screen.queryByRole('button', { name: 'Choose Keys' })).toBeNull();
    // A modifier-tap event emitted when WebView misses the main key must not replace the binding.
    fireEvent.keyDown(recorder, { key: 'Meta', code: 'MetaLeft' });
    expect(recorder.textContent).toBe('Press shortcut');
    expect(calls('clipboard_record_shortcut_set')).toHaveLength(0);
    fireEvent.keyDown(recorder, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => {
      expect(recorder.textContent).toBe('⌘J');
      expect(recorder.getAttribute('aria-disabled')).toBeNull();
    });
    expect(calls('clipboard_record_shortcut_set')).toHaveLength(1);
    expect(bridge.snapshot.clipboardControls.shortcuts.note.binding).toEqual({ code: 'KeyJ', modifiers: ['meta'] });
  });

  it('shows shortcut explanation tooltips on hover or click and dismisses them on mouse leave', async () => {
    bridge.snapshot.clipboardControls.shortcuts.delete.binding = { ...bridge.snapshot.clipboardBinding! };
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));

    // Only the 4 non-obvious actions (plus any conflicting row) render tip icons.
    expect(document.querySelectorAll('.settings-shortcut-tip')).toHaveLength(5);
    expect(screen.queryByRole('button', { name: 'Open Settings info' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Preview info' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Bookmark/Remove bookmark info' })).toBeNull();

    // Hover shows the tooltip (one sentence per line), clicking while hovered keeps it open, and mouse leave dismisses it.
    const openTip = screen.getByRole('button', { name: 'Open Translation info' });
    fireEvent.mouseEnter(openTip);
    const openTooltip = screen.getByRole('tooltip');
    expect(openTooltip.textContent).toContain('selected text takes priority');
    expect(openTooltip.querySelectorAll('.clipboard-tip-lines > div')).toHaveLength(2);
    fireEvent.click(openTip);
    expect(screen.getByRole('tooltip').textContent).toContain('selected text takes priority');
    fireEvent.mouseLeave(openTip);
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Direct click opens the tooltip, mouse leave dismisses it, and clicking again toggles it off.
    const pastePlainTip = screen.getByRole('button', { name: 'Paste as Plain Text info' });
    fireEvent.click(pastePlainTip);
    expect(screen.getByRole('tooltip').textContent).toContain('Pastes plain text');
    fireEvent.mouseLeave(pastePlainTip);
    expect(screen.queryByRole('tooltip')).toBeNull();
    fireEvent.click(pastePlainTip);
    expect(screen.getByRole('tooltip')).toBeTruthy();
    fireEvent.click(pastePlainTip);
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Global conflict surfaces a warning tooltip on otherwise plain items.
    const deleteTip = screen.getByRole('button', { name: 'Delete info' });
    expect(deleteTip.dataset.conflict).toBe('true');
    expect(deleteTip.closest('.settings-shortcut-name')?.querySelector('.settings-field-content')?.textContent).toBe('Delete');
    expect(deleteTip.closest('.settings-shortcut-row')?.children).toHaveLength(3);
    fireEvent.mouseEnter(deleteTip);
    expect(screen.getByRole('tooltip').textContent).toBe('Conflicts with an existing global shortcut.');
    fireEvent.mouseLeave(deleteTip);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('keeps other shortcut rows and restore actions active while toggling a clipboard shortcut', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const originalInvoke = bridge.invoke.getMockImplementation()!;
    let finishSave!: () => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_record_shortcut_set') {
        return new Promise<void>((resolve) => {
          finishSave = () => { void Promise.resolve(originalInvoke(name, args)).then(() => resolve()); };
        });
      }
      return originalInvoke(name, args);
    });

    const previewToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Preview' });
    const previewRecorder = screen.getByRole('button', { name: 'Preview shortcut' });
    const noteToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Add/Remove Note' });
    const noteRecorder = screen.getByRole('button', { name: 'Add/Remove Note shortcut' });
    const globalToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Open Clipboard History' });
    const restoreButtons = screen.getAllByRole<HTMLButtonElement>('button', { name: 'Restore Default Shortcuts' });

    fireEvent.click(previewToggle);
    await waitFor(() => expect(previewToggle.getAttribute('aria-disabled')).toBe('true'));
    expect(previewRecorder.getAttribute('aria-disabled')).toBe('true');
    expect(noteToggle.getAttribute('aria-disabled')).toBeNull();
    expect(noteRecorder.getAttribute('aria-disabled')).toBeNull();
    expect(globalToggle.getAttribute('aria-disabled')).toBeNull();
    expect(restoreButtons.every((button) => !button.disabled)).toBe(true);

    finishSave();
    await waitFor(() => {
      expect(previewToggle.checked).toBe(false);
      expect(previewToggle.getAttribute('aria-disabled')).toBeNull();
    });
  });

  it('rejects reusing a record chord across Record Actions and preserves valid updates', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const group = (name: string) => within(screen.getByRole('group', { name }));
    const record = (button: HTMLElement, key: { key: string; code: string; metaKey: boolean }) => {
      fireEvent.click(button);
      fireEvent.keyDown(window, key);
    };
    const plain = group('Record Actions').getByRole('button', { name: 'Paste as Plain Text shortcut' });
    record(plain, { key: 'i', code: 'KeyI', metaKey: true });
    await waitFor(() => expect(plain.textContent).toBe('⌘I'));
    record(plain, { key: 'Enter', code: 'Enter', metaKey: true });
    await waitFor(() => expect(plain.textContent).toBe('⌘↵'));
    const preview = group('Record Actions').getByRole('button', { name: 'Preview shortcut' });
    record(preview, { key: 'Enter', code: 'Enter', metaKey: true });
    expect(await screen.findByRole('alertdialog')).toBeTruthy();
    expect(preview.textContent).toBe('␣');
  });

  it('keeps panel shortcut changes separate and rejects a collision with another panel action', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const pin = screen.getByRole('button', { name: 'Pin/Unpin shortcut' });
    const toggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Pin/Unpin' });
    await user.click(toggle);
    await user.click(pin);
    fireEvent.keyDown(window, { key: 'd', code: 'KeyD', metaKey: true });
    const pinConflict = await screen.findByRole('alertdialog');
    expect(pinConflict.textContent).toContain('This key combination is already assigned to a shortcut in the same scope.');
    await user.click(within(pinConflict).getByRole('button', { name: 'OK' }));
    expect(pin.textContent).toBe('⌥⌘P');
    await user.click(pin);
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', altKey: true });
    await waitFor(() => expect(pin.textContent).toBe('⌥J'));
    expect(toggle.checked).toBe(false);
    expect(calls('clipboard_record_shortcut_set').at(-1)?.[1]).toEqual({ action: 'pin', binding: { code: 'KeyJ', modifiers: ['alt'] } });
    expect(calls('clipboard_shortcut_set')).toHaveLength(0);
  });

  it('syncs the capture switch with menu bar events and preserves recording types', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const capture = screen.getByRole('region', { name: 'Clipboard Recording' });
    const master = within(capture).getByRole<HTMLInputElement>('checkbox', { name: 'Record Clipboard History' });
    expect(master.checked).toBe(false);
    expect(within(capture).queryByRole('status')).toBeNull();
    await emit('clipboard_capture_changed', true);
    expect(master.checked).toBe(true);
    expect(within(capture).queryByRole('status')).toBeNull();
    expect(within(capture).getByRole('checkbox', { name: 'Images' }).getAttribute('aria-description')).toBeNull();
  });

  it('toggles content checkboxes only from the checkbox or keyboard and preserves them when recording resumes', async () => {
    const user = userEvent.setup();
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const image = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Images' });
    expect(image.checked).toBe(true);
    expect(image.matches(':disabled')).toBe(false);
    // Clicking the row label text must not accidentally toggle the checkbox.
    await user.click(screen.getByText('Images', { exact: true }));
    expect(image.checked).toBe(true);
    expect(calls('clipboard_recording_type_set')).toHaveLength(0);
    await user.click(image);
    await waitFor(() => { expect(image.checked).toBe(false); expect(image.hasAttribute('aria-disabled')).toBe(false); });
    expect(calls('clipboard_recording_type_set')[0][1]).toEqual({ kind: 'image', enabled: false });
    expect(screen.queryByText('Recording paused. Resume from the menu bar.')).toBeNull();
    await emit('clipboard_capture_changed', true);
    expect(image.checked).toBe(false);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Text' }));
    await waitFor(() => {
      const text = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Text' });
      expect(text.checked).toBe(false);
      expect(text.hasAttribute('aria-disabled')).toBe(false);
    });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Files' }));
    await screen.findByText('No content types selected. New copies won’t be recorded.');
    image.focus();
    await user.keyboard(' ');
    expect(image.checked).toBe(true);
    expect(calls('clipboard_recording_type_set').at(-1)?.[1]).toEqual({ kind: 'image', enabled: true });
  });

  it('records, cancels, clears and restores the shortcut, retaining it on conflict', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const control = () => screen.getByRole('button', { name: /Open Clipboard History shortcut/ });
    const shortcuts = screen.getByRole('region', { name: 'Global' });
    const restore = within(shortcuts).getByRole('button', { name: 'Restore Default Shortcuts' });
    fireEvent.click(control());
    expect(within(control()).getByText('Press shortcut')).toBeTruthy();
    fireEvent.keyDown(window, { key: 't', code: 'KeyT', metaKey: true });
    const conflict = await screen.findByRole('alertdialog');
    expect(conflict.textContent).toContain('Already assigned to Open Translation.');
    fireEvent.click(within(conflict).getByRole('button', { name: 'OK' }));
    expect(control().textContent).toBe('⌃`');
    fireEvent.click(control());
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(control().textContent).toBe('⌃⇧J'));
    expect(within(shortcuts).queryByRole('status')).toBeNull();
    fireEvent.click(control());
    fireEvent.click(control());
    expect(control().textContent).toBe('⌃⇧J');
    fireEvent.click(control());
    fireEvent.keyDown(window, { key: 'F6', code: 'F6' });
    await waitFor(() => expect(control().textContent).toBe('F6'));
    fireEvent.click(restore);
    await waitFor(() => expect(control().textContent).toBe('⌃`'));
    expect(within(shortcuts).queryByRole('status')).toBeNull();
    const clear = within(screen.getByRole('button', { name: 'Open Clipboard History shortcut' }).closest('.settings-shortcut-row')!).getByRole('button', { name: 'Clear shortcut' });
    clear.focus();
    fireEvent.click(clear);
    await waitFor(() => expect(control().textContent).toBe('Add Hotkey'));
    expect(within(shortcuts).queryByRole('status')).toBeNull();
    expect(document.activeElement).toBe(control());
  });

  it('clears and records a clipboard shortcut while it remains unchecked', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const checkbox = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Open Clipboard History' });
    const recorder = screen.getByRole<HTMLButtonElement>('button', { name: 'Open Clipboard History shortcut' });
    const clear = within(screen.getByRole('button', { name: 'Open Clipboard History shortcut' }).closest('.settings-shortcut-row')!).getByRole('button', { name: 'Clear shortcut' });
    await user.click(checkbox);
    expect(calls('clipboard_shortcut_set').at(-1)?.[1]).toEqual({ enabled: false });
    expect(checkbox.checked).toBe(false);
    expect(recorder.textContent).toBe('⌃`');
    expect(within(screen.getByRole('button', { name: 'Open Clipboard History shortcut' }).closest('.settings-shortcut-row')!).getByRole('button', { name: 'Clear shortcut' })).toBe(clear);
    await user.click(clear);
    expect(recorder.textContent).toBe('Add Hotkey');
    await user.click(recorder);
    expect(recorder.textContent).toBe('Press shortcut');
    fireEvent.keyDown(window, { key: 'k', code: 'KeyK', ctrlKey: true });
    await waitFor(() => expect(recorder.textContent).toBe('⌃K'));
    expect(checkbox.checked).toBe(false);
    await user.click(checkbox);
    expect(checkbox.checked).toBe(true);
    expect(recorder.textContent).toBe('⌃K');
  });

  it('disables recording on unsupported platforms and storage failure', async () => {
    bridge.snapshot.capabilities.clipboardWrite = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getByRole('checkbox', { name: 'Images' }).matches(':disabled')).toBe(true);
    expect(calls('clipboard_recording_type_set')).toHaveLength(0);
  });

  it('preserves a recording event delivered before the initial app snapshot', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'app_snapshot') {
        await emit('clipboard_capture_changed', true);
        return structuredClone(bridge.snapshot);
      }
      return invoke(name, args);
    });
    await mount('settings');
    fireEvent.click(await screen.findByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByText('Recording paused. Resume from the menu bar.')).toBeNull();
  });
});

describe('clipboard privacy, retention and behavior', () => {
  const excludedApps: { bundleId: string; name: string; iconDataUrl?: string }[] = [
    { bundleId: 'com.apple.Passwords', name: 'Passwords' },
    { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' },
  ];
  const defaultBreakdown = {
    text: { bytes: 1500, count: 12 },
    image: { bytes: 2000, count: 2 },
    files: { bytes: 500, count: 1 },
  };
  async function openSettings(apps = excludedApps) {
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return {
        excludedApps: apps,
        pasteAsPlainText: false,
      };
      if (name === 'clipboard_excluded_app_pick') return [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }, { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' }, { bundleId: 'com.example.synthetic', name: 'Synthetic App' }];
      if (name === 'clipboard_excluded_app_remove') return [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }, { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' }];
      if (name === 'records_storage_info') return { bytes: 4000, limit: 500, autoCleanupIntervalHours: 1, breakdown: defaultBreakdown };
      if (name === 'storage_location_info') {
        return {
          dataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: false,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        };
      }
      if (name === 'records_cleanup_preview') return { count: 4, token: 'preview-token', ...(!(args as { policy: unknown }).policy && { categories: [1, 2, 2] }) };
      if (name === 'records_cleanup_apply') {
        const categories = (args as { categories?: number }).categories;
        return { removed: categories === 6 ? 3 : 4, reclaimedBytes: categories === 6 ? 2_000_000 : 1_500_000, mediaCleanupFailed: false };
      }
      return invoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    await waitFor(() => expect(calls('clipboard_options_get').length).toBeGreaterThan(0));
    await screen.findByRole('region', { name: 'Display & Behavior' });
  }
  async function openPrivacySettings(apps = excludedApps) {
    await openSettings(apps);
    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    await screen.findByRole('region', { name: 'Ignore Rules' });
  }
  async function openStorageSettings() {
    await openSettings();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await screen.findByText('4 KB');
  }

  it('groups capture and display/behavior in Clipboard and Ignore Rules in Privacy with compact chips and on-demand inputs', async () => {
    await openSettings();
    for (const name of ['Clipboard Recording', 'Display & Behavior']) {
      expect(screen.getByRole('region', { name })).toBeTruthy();
    }
    expect(screen.queryByRole('region', { name: 'Ignore Rules' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Search' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Retention & Cleanup' })).toBeNull();
    const heading = screen.getByRole('heading', { level: 2, name: 'Clipboard Recording' });
    expect(heading.parentElement?.querySelector('[role=switch]')).toBeNull();
    const types = screen.getByRole('group', { name: 'Content types' });
    expect(within(types).getAllByRole('checkbox')).toHaveLength(3);
    expect(within(types).queryByRole('switch')).toBeNull();
    expect(within(types).getByText('Stored as paths only; original files aren’t copied')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    const ignoreRules = await screen.findByRole('region', { name: 'Ignore Rules' });
    expect(within(ignoreRules).getAllByRole('heading')).toHaveLength(1);
    expect(ignoreRules.querySelectorAll('.settings-group')).toHaveLength(1);
    expect(ignoreRules.querySelectorAll('.clipboard-ignore-block')).toHaveLength(4);
    expect(ignoreRules.querySelectorAll('.clipboard-tip-trigger')).toHaveLength(0);
    expect(within(ignoreRules).queryAllByRole('textbox')).toHaveLength(0);
    expect(ignoreRules.textContent).toContain('Checks the active app only.');
    expect(ignoreRules.textContent).not.toContain('Built-in concealed');
    expect(ignoreRules.textContent).not.toContain('Matches newly copied');
    expect(within(ignoreRules).getByRole('button', { name: 'Add App' }).getAttribute('aria-description')).toBe('Checks the active app only.');
    const addType = within(ignoreRules).getByRole('button', { name: 'Add Pasteboard Type' });
    fireEvent.click(addType);
    const typeInput = within(ignoreRules).getByRole<HTMLInputElement>('textbox', { name: 'Pasteboard Types' });
    expect(typeInput.placeholder).toBe('org.example.SecretType');
    expect(document.activeElement).toBe(typeInput);
    fireEvent.keyDown(typeInput, { key: 'Escape' });
    expect(within(ignoreRules).queryByRole('textbox', { name: 'Pasteboard Types' })).toBeNull();
    expect(document.activeElement).toBe(addType);
    const addRegex = within(ignoreRules).getByRole('button', { name: 'Add Text Pattern' });
    fireEvent.click(addRegex);
    const regexInput = within(ignoreRules).getByRole<HTMLInputElement>('textbox', { name: 'Text Patterns' });
    expect(regexInput.placeholder).toBe('^sk-[A-Za-z0-9]+$');
    fireEvent.blur(regexInput);
    expect(within(ignoreRules).queryByRole('textbox', { name: 'Text Patterns' })).toBeNull();
    await emit('locale_changed', 'zh-CN');
    expect(screen.getByRole('heading', { level: 2, name: '忽略规则' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '添加应用' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '添加粘贴板类型' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '添加文本正则' })).toBeTruthy();
    await emit('locale_changed', 'en');
  });

  it('does not expose the retired automatic image indexing toggle', async () => {
    await openSettings();
    expect(screen.queryByRole('region', { name: 'Index image text automatically' })).toBeNull();
    expect(screen.queryByRole('checkbox', { name: 'Index image text automatically' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'About Image Text Indexing' })).toBeNull();
    expect(calls('clipboard_auto_image_index_set')).toHaveLength(0);
  });

  it('omits empty app lists and renders no extra hint tooltips when app names are unique', async () => {
    await openPrivacySettings([]);
    expect(screen.queryByRole('tooltip')).toBeNull();
    expect(screen.queryByRole('list', { name: 'Apps' })).toBeNull();
    const ignoreRules = screen.getByRole('region', { name: 'Ignore Rules' });
    expect(ignoreRules.querySelector('.clipboard-tip-trigger')).toBeNull();
  });

  it('shows the native icon next to the app name and falls back when the icon is absent or fails to load', async () => {
    const icon = 'data:image/png;base64,c3ludGhldGlj';
    await openPrivacySettings([{ ...excludedApps[0], iconDataUrl: icon }, excludedApps[1]]);
    const list = screen.getByRole('list', { name: 'Apps' });
    const known = screen.getByText('Passwords').closest('li')!;
    const missing = screen.getByText('Keychain Access').closest('li')!;
    const image = known.querySelector('img')!;
    expect(image.getAttribute('src')).toBe(icon);
    expect(image.alt).toBe('');
    expect(missing.querySelector('svg.clipboard-excluded-icon')).toBeTruthy();
    fireEvent.error(image);
    expect(known.querySelector('svg.clipboard-excluded-icon')).toBeTruthy();
    expect(within(list).getByText('Passwords')).toBeTruthy();
  });

  it('shows and manages excluded apps directly even when recording is off', async () => {
    await openPrivacySettings();
    const list = await screen.findByRole('list', { name: 'Apps' });
    expect(list.textContent).toContain('Passwords');
    expect(list.textContent).toContain('Keychain Access');
    expect(list.textContent).not.toContain('com.apple.Passwords');
    expect(screen.getByText('Passwords').title).toBe('com.apple.Passwords');
    expect(screen.queryByRole('dialog', { name: 'Apps' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Add App' }));
    await screen.findByText('Synthetic App');
    fireEvent.click(screen.getByRole('button', { name: 'Remove Synthetic App' }));
    await waitFor(() => expect(screen.queryByText('Synthetic App')).toBeNull());
    expect(calls('clipboard_excluded_app_remove')[0][1]).toEqual({ bundleId: 'com.example.synthetic' });
  });

  it('discloses ambiguous app identifiers on demand with keyboard-dismissible tips and removes by exact identifier', async () => {
    await openPrivacySettings([...excludedApps, { bundleId: 'com.example.passwords', name: 'Passwords' }]);
    for (const bundleId of ['com.apple.Passwords', 'com.example.passwords']) {
      expect(screen.queryByText(bundleId)).toBeNull();
      const tip = screen.getByRole('button', { name: `About Passwords (${bundleId})` });
      fireEvent.click(tip);
      const panel = screen.getByRole('tooltip');
      expect(within(panel).getByText(bundleId)).toBeTruthy();
      expect(within(panel).queryByRole('button')).toBeNull();
      expect(tip.getAttribute('aria-describedby')).toBe(panel.id);
      expect(document.activeElement).toBe(tip);
      fireEvent.keyDown(tip, { key: 'Escape' });
      expect(screen.queryByRole('tooltip')).toBeNull();
      fireEvent.click(tip);
      fireEvent.pointerDown(screen.getByRole('button', { name: 'Add App' }));
      expect(screen.queryByRole('tooltip')).toBeNull();
    }
    fireEvent.click(screen.getByRole('button', { name: 'Remove Passwords (com.example.passwords)' }));
    await waitFor(() => expect(screen.getAllByText('Passwords')).toHaveLength(1));
    expect(calls('clipboard_excluded_app_remove')[0][1]).toEqual({ bundleId: 'com.example.passwords' });
    expect(screen.queryByText('com.apple.keychainaccess')).toBeNull();
  });

  it('defaults to 500 items, 0 days, 1 hr cleanup interval, auto-saves after 2s inactivity without Save button, and confirms a lower custom count', async () => {
    await openStorageSettings();
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const interval = screen.getByRole<HTMLInputElement>('textbox', { name: 'Auto Cleanup Interval' });
    expect(limit.value).toBe('500');
    expect(age.value).toBe('0');
    expect(interval.value).toBe('1');
    expect(screen.queryByText('Keep History For')).toBeNull();
    expect(limit.getAttribute('aria-description')).toContain('0 means unlimited');

    vi.useFakeTimers();
    try {
      for (const value of ['-1', '5.5', '1000001']) {
        fireEvent.change(limit, { target: { value } });
        expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
        expect(limit.getAttribute('aria-invalid')).toBe('true');
      }
      await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
      expect(calls('records_cleanup_preview')).toHaveLength(0);

      fireEvent.change(limit, { target: { value: '13' } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      expect(calls('records_cleanup_preview')).toHaveLength(0);

      // Continuing to type resets the 2-second inactivity timer.
      fireEvent.change(limit, { target: { value: '137' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(1999); });
      expect(calls('records_cleanup_preview')).toHaveLength(0);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });

      const dialog = screen.getByRole('alertdialog');
      expect(dialog.textContent).toContain('permanently removes 4 unprotected items');
      expect(calls('records_cleanup_preview')[0][1]).toEqual({ policy: { limit: 137, autoCleanupIntervalHours: 1 } });
      const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
      const applyBtn = within(dialog).getByRole('button', { name: 'Apply & Remove' });
      expect(applyBtn).toBe(document.activeElement);
      expect(cancel.textContent).toBe('CancelEsc');
      expect(applyBtn.textContent).toBe('Apply & Remove↵');
      fireEvent.keyDown(applyBtn, { key: 'Escape' });
      expect(limit.value).toBe('500');
      expect(calls('records_cleanup_apply')).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it('auto-saves unlimited count (0) and auto cleanup interval after 2s inactivity without dialog when preview affects no items', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    let limit = 500;
    let autoCleanupIntervalHours = 1;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      const request = args as { policy?: { limit: number; autoCleanupIntervalHours: number } };
      if (name === 'records_storage_info') return { bytes: 1900, limit, autoCleanupIntervalHours, breakdown: defaultBreakdown };
      if (name === 'records_cleanup_preview') return { count: 0, token: 'empty-preview' };
      if (name === 'records_cleanup_apply') {
        limit = request.policy!.limit;
        autoCleanupIntervalHours = request.policy!.autoCleanupIntervalHours;
        return { removed: 0, mediaCleanupFailed: false };
      }
      return invoke(name, args);
    });
    vi.useFakeTimers();
    try {
      fireEvent.change(screen.getByRole('textbox', { name: 'Max History Items' }), { target: { value: '0' } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(calls('records_cleanup_apply')[0][1]).toEqual({
        policy: { limit: 0, autoCleanupIntervalHours: 1 },
        token: 'empty-preview',
      });
      expect(screen.queryByRole('alertdialog')).toBeNull();

      fireEvent.change(screen.getByRole('textbox', { name: 'Auto Cleanup Interval' }), { target: { value: '6' } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(calls('records_cleanup_apply').at(-1)?.[1]).toEqual({
        policy: { limit: 0, autoCleanupIntervalHours: 6 },
        token: 'empty-preview',
      });
      expect(screen.queryByRole('alertdialog')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('confirms changing custom retention period days without changing count limit', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    fireEvent.change(age, { target: { value: '14' } });
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    fireEvent.submit(age.closest('form')!);
    const dialog = await screen.findByRole('alertdialog', { name: 'Change history retention?' });
    expect(dialog.textContent).toContain('4 unprotected items');
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Apply & Remove' }));
    await waitFor(() => expect(calls('records_cleanup_apply').at(-1)?.[1]).toEqual({
      policy: { limit: 500, maxAgeDays: 14, autoCleanupIntervalHours: 1 },
      token: 'preview-token',
    }));
  });

  it('runs manual cleanup for selected record categories by keyboard, shows in-card status without floating toast, and refreshes storage', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') return { bytes: 2000, limit: 500, autoCleanupIntervalHours: 1, breakdown: { text: { bytes: 1000, count: 5 }, image: { bytes: 1000, count: 1 }, files: { bytes: 0, count: 0 } } };
      return invoke(name, args);
    });
    expect(screen.queryByText('Clear Last 15 Minutes')).toBeNull();
    const trigger = screen.getByRole('button', { name: 'Manual Cleanup' });
    expect(trigger.parentElement?.contains(screen.getByRole('heading', { name: 'Storage Usage' }))).toBe(true);
    fireEvent.click(trigger);
    const dialog = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    const confirm = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Clean Up' });
    const checkbox = (name: RegExp) => within(dialog).getByRole<HTMLInputElement>('checkbox', { name });
    const options = within(dialog).getAllByRole<HTMLInputElement>('checkbox');
    expect(options).toHaveLength(4);
    expect(options.every((item) => !item.checked)).toBe(true);
    expect(dialog.querySelector('p')).toBeNull();
    expect(dialog.hasAttribute('aria-describedby')).toBe(false);
    expect(confirm.disabled).toBe(true);
    expect(confirm.textContent).toBe('Clean Up↵');
    fireEvent.keyDown(within(dialog).getByRole('button', { name: 'Cancel' }), { key: 'Enter' });
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    fireEvent.click(checkbox(/^Bookmarks/));
    fireEvent.click(checkbox(/^Pinned/));
    expect(confirm.disabled).toBe(false);
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    // WebKit can focus the modal itself when clicking its contents.
    dialog.tabIndex = -1;
    dialog.focus();
    expect(document.activeElement).toBe(dialog);
    fireEvent.keyDown(dialog, { key: 'Enter' });
    await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('2 KB'));
    expect(screen.queryByText('4 KB')).toBeNull();
    expect(document.querySelector('.storage-toast')).toBeNull();
    const usageRegion = screen.getByRole('region', { name: 'Storage Usage' });
    expect(within(usageRegion).getByRole('status').textContent).toBe('Cleaned up 3 items, freed ~2 MB');
    expect(within(screen.getByRole('region', { name: 'Retention & Cleanup' })).queryByRole('status')).toBeNull();
    expect(calls('records_cleanup_apply')[0][1]).toEqual({ policy: null, categories: 6, token: 'preview-token' });
    expect(calls('records_storage_info').length).toBeGreaterThanOrEqual(2);
  });

  it('refreshes storage and reports an image cleanup failure after records were removed', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_cleanup_apply') return { removed: 1, reclaimedBytes: 512_000, mediaCleanupFailed: true };
      if (name === 'records_storage_info') return { bytes: 2000, limit: 500, breakdown: { text: { bytes: 2000, count: 5 }, image: { bytes: 0, count: 0 }, files: { bytes: 0, count: 0 } } };
      return invoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Manual Cleanup' }));
    const dialog = await screen.findByRole('alertdialog');
    fireEvent.click(within(dialog).getByRole('checkbox', { name: /^Ordinary/ }));
    fireEvent.click(within(dialog).getByRole('button', { name: 'Clean Up' }));
    await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('2 KB'));
    expect(document.querySelector('.storage-toast')).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Storage Usage' })).getByRole('status').textContent).toBe('Cleaned up 1 item, freed ~512 KB');
    expect(screen.getByRole('alert').textContent).toContain('some local image copies');
  });

  it('does not enable confirmation when the clipboard history is empty', async () => {
    await openStorageSettings();
    bridge.invoke.mockResolvedValueOnce({ count: 0, token: 'empty-preview', categories: [0, 0, 0] });
    fireEvent.click(screen.getByRole('button', { name: 'Manual Cleanup' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.querySelector('p')).toBeNull();
    const boxes = within(dialog).getAllByRole<HTMLInputElement>('checkbox');
    expect(boxes).toHaveLength(4);
    expect(boxes.every((item) => item.disabled)).toBe(true);
    expect(within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Clean Up' }).disabled).toBe(true);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(calls('records_cleanup_apply')).toHaveLength(0);
  });

  it('requires another preview if the history changed and never retries deletion on its own', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_cleanup_apply') throw 'clipboard_cleanup_changed';
      return invoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Manual Cleanup' }));
    const dialog = await screen.findByRole('alertdialog');
    fireEvent.click(within(dialog).getByRole('checkbox', { name: /^Ordinary/ }));
    fireEvent.click(within(dialog).getByRole('button', { name: 'Clean Up' }));
    await screen.findByText(/History changed/);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('records_cleanup_preview')).toHaveLength(1);
    expect(calls('records_cleanup_apply')).toHaveLength(1);
  });

  it('offers four mutually exclusive search rules and keeps all scopes active without extra scope checkboxes', async () => {
    await openSettings();
    expect(screen.queryByRole('group', { name: 'Search Scope' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Search Rule: Exact Match' }));
    expect(screen.getAllByRole('option').map((option) => option.textContent)).toEqual(['Exact Match', 'Fuzzy Match', 'Regular Expression', 'Mixed Match']);
    fireEvent.click(screen.getByRole('option', { name: 'Fuzzy Match' }));
    const fuzzy = await screen.findByRole('button', { name: 'Search Rule: Fuzzy Match' });
    expect(calls('clipboard_search_set').at(-1)?.[1]).toEqual({ search: { mode: 'fuzzy', body: true, note: true, imageText: true } });
    fireEvent.click(fuzzy);
    fireEvent.click(screen.getByRole('option', { name: 'Regular Expression' }));
    await screen.findByRole('button', { name: 'Search Rule: Regular Expression' });
    expect(calls('clipboard_search_set').at(-1)?.[1]).toEqual({ search: { mode: 'regex', body: true, note: true, imageText: true } });
    fireEvent.click(screen.getByRole('button', { name: 'Search Rule: Regular Expression' }));
    fireEvent.click(screen.getByRole('option', { name: 'Mixed Match' }));
    await screen.findByRole('button', { name: 'Search Rule: Mixed Match' });
    expect(calls('clipboard_search_set').at(-1)?.[1]).toEqual({ search: { mode: 'mixed', body: true, note: true, imageText: true } });
  });

  it('toggles clipboard recording in Settings, manages custom UTI/regex ignore rules, and configures launch at login and preview lines under General', async () => {
    const types: string[] = [];
    const regexps: string[] = [];
    await openSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_ignored_type_add') {
        const value = (args as { pasteboardType: string }).pasteboardType;
        if (value.includes(' ')) throw 'clipboard_invalid_pasteboard_type';
        types.push(value);
        return [...types];
      }
      if (name === 'clipboard_ignored_type_remove') {
        const value = (args as { pasteboardType: string }).pasteboardType;
        const idx = types.indexOf(value);
        if (idx >= 0) types.splice(idx, 1);
        return [...types];
      }
      if (name === 'clipboard_ignored_regex_add') {
        const value = (args as { pattern: string }).pattern;
        if (value === '[invalid') throw 'clipboard_invalid_regex';
        regexps.push(value);
        return [...regexps];
      }
      if (name === 'clipboard_ignored_regex_remove') {
        const value = (args as { pattern: string }).pattern;
        const idx = regexps.indexOf(value);
        if (idx >= 0) regexps.splice(idx, 1);
        return [...regexps];
      }
      return invoke(name, args);
    });

    const recordToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Record Clipboard History' });
    expect(recordToggle.checked).toBe(false);
    fireEvent.click(recordToggle);
    await waitFor(() => expect(calls('clipboard_capture_set').at(-1)?.[1]).toEqual({ enabled: true }));
    expect(recordToggle.checked).toBe(true);

    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    const ignoreRules = await screen.findByRole('region', { name: 'Ignore Rules' });
    const addType = within(ignoreRules).getByRole('button', { name: 'Add Pasteboard Type' });
    fireEvent.click(addType);
    const typeInput = within(ignoreRules).getByRole('textbox', { name: 'Pasteboard Types' });
    const typeSection = within(typeInput.closest('.clipboard-ignore-block')! as HTMLElement);
    fireEvent.change(typeInput, { target: { value: 'bad type' } });
    fireEvent.click(typeSection.getByRole('button', { name: 'Add' }));
    await typeSection.findByRole('alert');
    fireEvent.change(typeInput, { target: { value: 'org.example.SecretType' } });
    fireEvent.click(typeSection.getByRole('button', { name: 'Add' }));
    await typeSection.findByText('org.example.SecretType');
    const removeType = typeSection.getByRole('button', { name: 'Remove org.example.SecretType' });
    removeType.focus();
    fireEvent.click(removeType);
    await waitFor(() => expect(typeSection.queryByText('org.example.SecretType')).toBeNull());
    expect(document.activeElement).toBe(addType);

    const addRegex = within(ignoreRules).getByRole('button', { name: 'Add Text Pattern' });
    fireEvent.click(addRegex);
    const regexInput = within(ignoreRules).getByRole('textbox', { name: 'Text Patterns' });
    const regexSection = within(regexInput.closest('.clipboard-ignore-block')! as HTMLElement);
    fireEvent.change(regexInput, { target: { value: '[invalid' } });
    fireEvent.click(regexSection.getByRole('button', { name: 'Add' }));
    await regexSection.findByRole('alert');
    fireEvent.change(regexInput, { target: { value: '^sk-[0-9]+$' } });
    fireEvent.click(regexSection.getByRole('button', { name: 'Add' }));
    await regexSection.findByText('^sk-[0-9]+$');
    const removeRegex = regexSection.getByRole('button', { name: 'Remove ^sk-[0-9]+$' });
    removeRegex.focus();
    fireEvent.click(removeRegex);
    await waitFor(() => expect(regexSection.queryByText('^sk-[0-9]+$')).toBeNull());
    expect(document.activeElement).toBe(addRegex);

    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    const launch = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
    expect(launch.checked).toBe(false);
    fireEvent.click(launch);
    await waitFor(() => expect(calls('launch_at_login_set').at(-1)?.[1]).toEqual({ enabled: true }));
    expect(launch.checked).toBe(true);
    expect(screen.queryByRole('button', { name: /^Clipboard Preview Lines:/ })).toBeNull();
  });

  it('saves automatic paste format without showing an activation mode', async () => {
    await openSettings();
    fireEvent.click(screen.getByRole('button', { name: 'Automatic Paste Format: Keep Original Formatting' }));
    fireEvent.click(screen.getByRole('option', { name: 'Paste as Plain Text' }));
    const plain = await screen.findByRole('button', { name: 'Automatic Paste Format: Paste as Plain Text' });
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ pasteAsPlainText: true });
    expect(screen.queryByRole('button', { name: /When Activating an Item/ })).toBeNull();
    fireEvent.click(plain);
    fireEvent.click(screen.getByRole('option', { name: 'Keep Original Formatting' }));
    await screen.findByRole('button', { name: 'Automatic Paste Format: Keep Original Formatting' });
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ pasteAsPlainText: false });
  });

  it('removes retired Copy and Translation shortcut groups from HotKey settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.queryByRole('button', { name: 'Copy shortcut' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Copy Primary Translation shortcut' })).toBeNull();
    expect(screen.queryByRole('group', { name: 'Translation' })).toBeNull();
  });

  it('previews and applies custom MB clipboard storage space limits while preserving existing retention fields', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    let storedPolicy: { limit: number; maxAgeDays?: number; maxStorageMb?: number } = { limit: 500, maxAgeDays: 7 };
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return { excludedApps, pasteAsPlainText: false };
      if (name === 'records_storage_info') return { bytes: 8000, ...storedPolicy };
      if (name === 'records_cleanup_preview') return { count: 2, token: 'storage-limit-token' };
      if (name === 'records_cleanup_apply') {
        const next = (args as { policy?: typeof storedPolicy }).policy;
        if (next) storedPolicy = next;
        return { removed: 2, mediaCleanupFailed: false };
      }
      return invoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const storageLimit = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Storage Limit' });
    expect(storageLimit.value).toBe('0');
    expect(storageLimit.closest('.settings-history-limit')?.querySelector('.settings-input-unit')?.textContent).toBe('MB');
    const storageLimitTip = screen.getByRole('button', { name: 'Storage Limit info' });
    fireEvent.mouseEnter(storageLimitTip);
    expect(screen.getByRole('tooltip').textContent).toContain('0 means no limit');
    fireEvent.mouseLeave(storageLimitTip);
    expect(screen.queryByRole('tooltip')).toBeNull();

    for (const invalid of ['-1', '12.5', '100001']) {
      fireEvent.change(storageLimit, { target: { value: invalid } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      expect(storageLimit.getAttribute('aria-invalid')).toBe('true');
    }

    vi.useFakeTimers();
    try {
      fireEvent.change(storageLimit, { target: { value: '300' } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      const dialog = screen.getByRole('alertdialog', { name: 'Change history retention?' });
      fireEvent.click(within(dialog).getByRole('button', { name: /Apply & Remove/i }));
      await act(async () => { await Promise.resolve(); });
      expect(storageLimit.value).toBe('300');
      expect(calls('records_cleanup_apply').at(-1)?.[1]).toEqual({
        policy: { limit: 500, maxAgeDays: 7, maxStorageMb: 300, autoCleanupIntervalHours: 1 },
        token: 'storage-limit-token',
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('edits pre-populated pasteboard types inline with 2s inactivity auto-save and toggles privacy presets', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    let types = [
      'Pasteboard generator type',
      'com.agilebits.onepassword',
      'com.typeit4me.clipping',
      'de.petermaurer.TransientPasteboardType',
      'net.antelle.keeweb',
    ];
    let ignoreSecrets = false;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return { excludedApps, ignoredPasteboardTypes: [...types], ignoredRegexps: [], ignoreSecrets, pasteAsPlainText: false };
      }
      if (name === 'clipboard_ignored_type_update') {
        const { oldPasteboardType, newPasteboardType } = args as { oldPasteboardType: string; newPasteboardType: string };
        types = types.map((entry) => entry === oldPasteboardType ? newPasteboardType : entry);
        return [...types];
      }
      if (name === 'clipboard_ignored_type_add') {
        const { pasteboardType } = args as { pasteboardType: string };
        if (!types.includes(pasteboardType)) types = [...types, pasteboardType];
        return [...types];
      }
      if (name === 'clipboard_ignored_type_remove') {
        const { pasteboardType } = args as { pasteboardType: string };
        types = types.filter((entry) => entry !== pasteboardType);
        return [...types];
      }
      if (name === 'clipboard_ignore_secrets_set') {
        ignoreSecrets = Boolean((args as { enabled: boolean }).enabled);
        return ignoreSecrets;
      }
      return invoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    const ignoreRules = await screen.findByRole('region', { name: 'Ignore Rules' });
    await within(ignoreRules).findByText('Pasteboard generator type');
    await within(ignoreRules).findByText('com.agilebits.onepassword');

    // Inline edit a pre-populated type without a Save button; auto-saves after 2s inactivity.
    vi.useFakeTimers();
    try {
      fireEvent.click(within(ignoreRules).getByRole('button', { name: 'Edit com.agilebits.onepassword' }));
      const editInput = within(ignoreRules).getByRole<HTMLInputElement>('textbox', { name: 'Edit com.agilebits.onepassword' });
      expect(within(ignoreRules).queryByRole('button', { name: 'Save' })).toBeNull();
      fireEvent.change(editInput, { target: { value: 'com.custom.vault' } });
      expect(within(ignoreRules).queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(1999); });
      expect(calls('clipboard_ignored_type_update')).toHaveLength(0);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(within(ignoreRules).getByText('com.custom.vault')).toBeTruthy();
      expect(calls('clipboard_ignored_type_update').at(-1)?.[1]).toEqual({
        oldPasteboardType: 'com.agilebits.onepassword',
        newPasteboardType: 'com.custom.vault',
      });
    } finally {
      vi.useRealTimers();
    }

    // Toggle Universal Clipboard adds/removes com.apple.is-remote-clipboard.
    const universal = within(ignoreRules).getByRole<HTMLInputElement>('checkbox', { name: 'Ignore Universal Clipboard' });
    expect(universal.checked).toBe(false);
    fireEvent.click(universal);
    await waitFor(() => expect(universal.checked).toBe(true));
    expect(calls('clipboard_ignored_type_add').at(-1)?.[1]).toEqual({ pasteboardType: 'com.apple.is-remote-clipboard' });
    await within(ignoreRules).findByText('com.apple.is-remote-clipboard');

    // Restore default pasteboard types resets custom/deleted rules while keeping Universal Clipboard state.
    const defaultTypes = [
      'Pasteboard generator type',
      'com.agilebits.onepassword',
      'com.typeit4me.clipping',
      'de.petermaurer.TransientPasteboardType',
      'net.antelle.keeweb',
    ];
    const baseTypeInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_ignored_types_reset') {
        types = types.includes('com.apple.is-remote-clipboard')
          ? [...defaultTypes, 'com.apple.is-remote-clipboard']
          : [...defaultTypes];
        return [...types];
      }
      return baseTypeInvoke(name, args);
    });
    const resetBtn = within(ignoreRules).getByRole<HTMLButtonElement>('button', { name: 'Restore default pasteboard types' });
    expect(resetBtn.disabled).toBe(false); // One default was edited to com.custom.vault above.
    fireEvent.click(resetBtn);
    await waitFor(() => expect(calls('clipboard_ignored_types_reset')).toHaveLength(1));
    await within(ignoreRules).findByText('com.agilebits.onepassword');
    expect(within(ignoreRules).queryByText('com.custom.vault')).toBeNull();
    expect(universal.checked).toBe(true);
    expect(resetBtn.disabled).toBe(true);

    fireEvent.click(universal);
    await waitFor(() => expect(universal.checked).toBe(false));
    expect(calls('clipboard_ignored_type_remove').at(-1)?.[1]).toEqual({ pasteboardType: 'com.apple.is-remote-clipboard' });
    expect(resetBtn.disabled).toBe(true);

    // Toggle built-in sensitive credential interception.
    const secrets = within(ignoreRules).getByRole<HTMLInputElement>('checkbox', { name: 'Ignore Sensitive Credentials' });
    expect(secrets.checked).toBe(false);
    fireEvent.click(secrets);
    await waitFor(() => expect(secrets.checked).toBe(true));
    expect(calls('clipboard_ignore_secrets_set').at(-1)?.[1]).toEqual({ enabled: true });
  });

  it('toggles auto-open preview, shows range tooltip, and auto-saves valid preview delay after 2s inactivity', async () => {
    await openSettings();
    const behavior = screen.getByRole('region', { name: 'Display & Behavior' });
    const toggle = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Auto-open Preview' });
    const delay = within(behavior).getByRole<HTMLInputElement>('textbox', { name: 'Preview Delay' });
    const tip = within(behavior).getByRole('button', { name: 'Preview Delay info' });
    expect(toggle.checked).toBe(false);
    expect(delay.value).toBe('1000');
    expect(delay.disabled).toBe(true);

    // Range tip sits beside the Preview Delay label and opens on hover/click.
    expect(tip.closest('.settings-shortcut-name')?.querySelector('label')?.textContent).toBe('Preview Delay');
    fireEvent.mouseEnter(tip);
    expect(screen.getByRole('tooltip').textContent).toContain('0–5000 ms');
    fireEvent.mouseLeave(tip);
    expect(screen.queryByRole('tooltip')).toBeNull();

    fireEvent.click(toggle);
    await waitFor(() => expect(toggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewEnabled: true });
    expect(delay.disabled).toBe(false);

    // Editing never renders a Save button and waits 2s of inactivity before saving.
    vi.useFakeTimers();
    try {
      const beforeEdits = calls('clipboard_behavior_set').length;
      fireEvent.change(delay, { target: { value: '0' } });
      expect(within(behavior).queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(1999); });
      expect(calls('clipboard_behavior_set')).toHaveLength(beforeEdits);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 0 });

      fireEvent.change(delay, { target: { value: '45' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(1200); });
      fireEvent.change(delay, { target: { value: '450' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(1999); });
      expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 0 });
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 450 });

      // Out-of-range values show an inline range alert linked via aria-describedby without saving, and blur explains the restored value.
      const countBeforeInvalid = calls('clipboard_behavior_set').length;
      fireEvent.change(delay, { target: { value: '5001' } });
      expect(delay.getAttribute('aria-invalid')).toBe('true');
      const delayAlert = within(behavior).getByRole('alert');
      expect(delay.getAttribute('aria-describedby')).toBe(delayAlert.id);
      expect(delayAlert.textContent).toBe('Enter a number from 0 to 5,000.');
      await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
      expect(calls('clipboard_behavior_set')).toHaveLength(countBeforeInvalid);
      fireEvent.blur(delay);
      expect(delay.value).toBe('450');
      expect(delay.getAttribute('aria-invalid')).toBeNull();
      expect(within(behavior).queryByRole('alert')).toBeNull();
      const delayRestored = within(behavior).getByRole('status');
      expect(delay.getAttribute('aria-describedby')).toBe(delayRestored.id);
      expect(delayRestored.textContent).toBe('Restored previous value (allowed: 0–5,000).');
      fireEvent.focus(delay);
      expect(within(behavior).queryByRole('status')).toBeNull();
    } finally {
      vi.useRealTimers();
    }

    // Disabling keeps the saved delay visible while locking the field.
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle.checked).toBe(false));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewEnabled: false });
    expect(delay.value).toBe('450');
    expect(delay.disabled).toBe(true);
  });

  it('configures left click and middle click actions independently without locking hover preview', async () => {
    await openSettings();
    const behavior = screen.getByRole('region', { name: 'Display & Behavior' });
    const leftClickTrigger = () => within(behavior).getByRole<HTMLButtonElement>('button', { name: /^Left Click:/ });
    const middleClickTrigger = () => within(behavior).getByRole<HTMLButtonElement>('button', { name: /^Middle Click:/ });
    const autoPreview = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Auto-open Preview' });

    // Defaults: Left Click = Click to paste, Middle Click = None, no separate Left Double-Click dropdown.
    expect(leftClickTrigger().getAttribute('aria-label')).toBe('Left Click: Click to paste');
    expect(within(behavior).queryByRole('button', { name: /^Left Double-Click:/ })).toBeNull();
    expect(middleClickTrigger().getAttribute('aria-label')).toBe('Middle Click: None');

    // Left Click exposes the 5 unified single/double-click options.
    fireEvent.click(leftClickTrigger());
    expect(screen.getAllByRole('option').map((el) => el.textContent)).toEqual([
      'Click to paste',
      'Double-click to paste',
      'Click to copy',
      'Double-click to copy',
      'None',
    ]);
    fireEvent.click(screen.getByRole('option', { name: 'Double-click to paste' }));
    await waitFor(() => expect(leftClickTrigger().getAttribute('aria-label')).toBe('Left Click: Double-click to paste'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ leftClickAction: 'doubleClickPaste' });

    // Middle Click exposes 4 options independently and does not lock Auto-open Preview.
    fireEvent.click(middleClickTrigger());
    expect(screen.getAllByRole('option').map((el) => el.textContent)).toEqual([
      'None',
      'Paste',
      'Copy',
      'Toggle details',
    ]);
    fireEvent.click(screen.getByRole('option', { name: 'Toggle details' }));
    await waitFor(() => expect(middleClickTrigger().getAttribute('aria-label')).toBe('Middle Click: Toggle details'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ middleClickAction: 'toggleDetail' });

    expect(autoPreview.disabled).toBe(false);
    fireEvent.click(autoPreview);
    await waitFor(() => expect(autoPreview.checked).toBe(true));
  });

  it('uses consistent hover tips across settings pages and never toggles checkboxes from row text clicks', async () => {
    await openSettings();
    // Clicking row text in Clipboard settings does not toggle checkboxes.
    const autoPreview = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Auto-open Preview' });
    fireEvent.click(screen.getByText('Auto-open Preview'));
    expect(autoPreview.checked).toBe(false);
    expect(screen.queryByRole('button', { name: 'Images info' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Files info' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Automatic Paste Format info' })).toBeNull();
    expect(screen.queryByText('Affects auto-pasted text only')).toBeNull();
    expect(screen.queryByText('Opens details automatically after hovering over a record')).toBeNull();

    // Technical rules use concise multiline Info tips on hover and dismiss on mouse leave.
    for (const [tipName, snippet, expectedLines] of [
      ['Link Previews info', 'default link icon', 3],
      ['Search Rule info', 'Mixed tries Exact', 3],
      ['Max Text Capture Size info', '1–16 MB', 2],
    ] as const) {
      const tip = screen.getByRole('button', { name: tipName });
      fireEvent.mouseEnter(tip);
      const panel = screen.getByRole('tooltip');
      expect(panel.textContent).toContain(snippet);
      if (expectedLines > 1) expect(panel.querySelectorAll('.clipboard-tip-lines > div')).toHaveLength(expectedLines);
      fireEvent.mouseLeave(tip);
      expect(screen.queryByRole('tooltip')).toBeNull();
    }

    // Privacy shows direct subtitles for presets/apps/accessibility and Info tips for technical rules.
    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    const universal = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Ignore Universal Clipboard' });
    fireEvent.click(screen.getByText('Ignore Universal Clipboard'));
    expect(universal.checked).toBe(false);
    expect(screen.getByText('Checks the active app only.')).toBeTruthy();
    expect(screen.getByText('Used for selection translation and automatic paste')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Apps info' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Accessibility info' })).toBeNull();
    for (const [tipName, snippet, expectedLines] of [
      ['Text Patterns info', 'plain text only', 2],
    ] as const) {
      const tip = screen.getByRole('button', { name: tipName });
      fireEvent.mouseEnter(tip);
      const panel = screen.getByRole('tooltip');
      expect(panel.textContent).toContain(snippet);
      if (expectedLines > 1) expect(panel.querySelectorAll('.clipboard-tip-lines > div')).toHaveLength(expectedLines);
      fireEvent.mouseLeave(tip);
      expect(screen.queryByRole('tooltip')).toBeNull();
    }

    // Storage page renders the 5-minute tip without a manual refresh button, per-type breakdown, stacked proportion bar, and live updates.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await screen.findByText('4 KB');
    expect(screen.queryByRole('button', { name: 'Refresh Storage Estimate' })).toBeNull();
    const storageTip = screen.getByRole('button', { name: 'Estimated Storage info' });
    fireEvent.mouseEnter(storageTip);
    expect(screen.getByRole('tooltip').textContent).toContain('every 5 minutes');
    fireEvent.mouseLeave(storageTip);
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Locations & Logs keeps only Data Directory and Log Directory (no standalone Clear Cache row), with Log Directory subtitle inline.
    const locationRegion = screen.getByRole('region', { name: 'Locations & Logs' });
    expect(locationRegion.textContent).toContain('Runtime logs for troubleshooting');
    expect(within(locationRegion).queryByRole('button', { name: 'Log Directory info' })).toBeNull();
    expect(within(locationRegion).queryByRole('button', { name: 'Clear Cache' })).toBeNull();
    for (const [tipName, snippet, minLines] of [
      ['Data Directory info', 'Avoid cloud-synced folders', 3],
      ['Storage Limit info', '0 means no limit', 2],
      ['Auto Cleanup Interval info', 'stale thumbnails', 3],
    ] as const) {
      const tip = screen.getByRole('button', { name: tipName });
      fireEvent.mouseEnter(tip);
      const panel = screen.getByRole('tooltip');
      expect(panel.textContent).toContain(snippet);
      if (minLines > 1) expect(panel.querySelectorAll('.clipboard-tip-lines > div').length).toBeGreaterThanOrEqual(minLines);
      fireEvent.mouseLeave(tip);
      expect(screen.queryByRole('tooltip')).toBeNull();
    }

    const usageRegion = screen.getByRole('region', { name: 'Storage Usage' });
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(3);
    expect(within(usageRegion).getByText('12 items')).toBeTruthy();
    expect(within(usageRegion).getByText('1.5 KB')).toBeTruthy();
    expect(within(usageRegion).getByText('2 items')).toBeTruthy();
    expect(within(usageRegion).getByText('2 KB')).toBeTruthy();
    expect(within(usageRegion).getByText('1 item')).toBeTruthy();
    expect(within(usageRegion).getByText('500 B')).toBeTruthy();

    // Periodic 5-minute storage updates from the tray loop sync total and breakdown live.
    await emit('records_storage_changed', {
      bytes: 12_400_000,
      breakdown: {
        text: { bytes: 2_400_000, count: 20 },
        image: { bytes: 9_000_000, count: 3 },
        files: { bytes: 1_000_000, count: 1 },
      },
    });
    expect(within(usageRegion).getByText('12.4 MB')).toBeTruthy();
    expect(within(usageRegion).getByText('20 items')).toBeTruthy();
    expect(within(usageRegion).getByText('9 MB')).toBeTruthy();

    // General, Translation, Shortcuts, and Privacy share the same rules.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    const launch = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
    fireEvent.click(screen.getByText('Launch at Login'));
    expect(launch.checked).toBe(false);

    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const preview = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Preview' });
    fireEvent.click(screen.getByText('Preview'));
    expect(preview.checked).toBe(true);
  });

  it('opens directly to Storage from initialSettingsPage and navigates on settings_page_requested', async () => {
    bridge.snapshot.initialSettingsPage = 'storage';
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') return { bytes: 4000, limit: 500, breakdown: defaultBreakdown };
      return invoke(name, args);
    });
    await mount('settings');
    expect(screen.getByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();
    await screen.findByText('4 KB');
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(screen.getByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    await emit('settings_page_requested', 'storage');
    expect(screen.getByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();
  });

  it('manages storage data directory and log directory with clear feedback and error handling', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'storage_open_data_dir' || name === 'storage_open_log_dir') return undefined;
      if (name === 'storage_data_dir_pick') {
        return {
          dataDir: '/Users/synthetic/NamiData',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: true,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        };
      }
      if (name === 'storage_data_dir_reset') {
        return {
          dataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: false,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        };
      }
      return invoke(name, args);
    });

    const locationRegion = screen.getByRole('region', { name: 'Locations & Logs' });
    const retentionRegion = screen.getByRole('region', { name: 'Retention & Cleanup' });
    expect(locationRegion.querySelectorAll('.clipboard-setting-icon')).toHaveLength(0);
    expect(retentionRegion.querySelectorAll('.clipboard-setting-icon')).toHaveLength(0);
    expect(locationRegion.querySelectorAll('.settings-field')).toHaveLength(2);
    expect(within(locationRegion).queryByRole('button', { name: 'Clear Cache' })).toBeNull();
    const locationItems = locationRegion.querySelectorAll('.storage-location-item');
    expect(locationItems).toHaveLength(2);
    expect(locationItems[0].querySelector('.storage-location-detail .storage-location-path')?.textContent).toBe('/Users/synthetic/Library/Application Support/dev.local.nami');
    expect(locationItems[0].querySelectorAll('.storage-location-detail .storage-location-actions button')).toHaveLength(3);
    expect(locationItems[1].querySelector('.storage-location-detail .storage-location-path')?.textContent).toBe('/Users/synthetic/Library/Logs/dev.local.nami');
    expect(locationItems[1].querySelectorAll('.storage-location-detail .storage-location-actions button')).toHaveLength(1);
    const resetBtn = within(locationRegion).getByRole<HTMLButtonElement>('button', { name: 'Reset to Default' });
    expect(resetBtn.disabled).toBe(true);

    // Open data & log folders via icon buttons.
    fireEvent.click(within(locationRegion).getByRole('button', { name: 'Open Folder' }));
    await waitFor(() => expect(calls('storage_open_data_dir')).toHaveLength(1));
    const openLogBtn = within(locationRegion).getByRole('button', { name: 'Open Log Folder' });
    expect(openLogBtn.textContent).toBe('');
    expect(openLogBtn.querySelector('svg')).toBeTruthy();
    fireEvent.click(openLogBtn);
    await waitFor(() => expect(calls('storage_open_log_dir')).toHaveLength(1));

    // Change data folder -> enables Reset to Default and updates displayed path.
    fireEvent.click(within(locationRegion).getByRole('button', { name: 'Change Folder' }));
    await within(locationRegion).findByText('/Users/synthetic/NamiData');
    expect(within(locationRegion).getByRole('status').textContent).toContain('Data directory updated and migrated.');
    expect(resetBtn.disabled).toBe(false);

    // Reset back to default folder.
    fireEvent.click(resetBtn);
    await within(locationRegion).findByText('/Users/synthetic/Library/Application Support/dev.local.nami');
    expect(within(locationRegion).getByRole('status').textContent).toContain('Restored default data directory.');
    expect(resetBtn.disabled).toBe(true);
    expect(calls('records_storage_info').every(([, args]) => args === undefined)).toBe(true);

    // Migration error surfaces specific alert.
    bridge.invoke.mockImplementationOnce(() => Promise.reject('storage_dir_not_empty'));
    fireEvent.click(within(locationRegion).getByRole('button', { name: 'Change Folder' }));
    expect((await within(locationRegion).findByRole('alert')).textContent).toContain('already contains Nami data files');
  });

  it('prevents Enter on Cancel from deleting in policy cleanup dialog, merges sibling retention drafts on submit, and flushes valid preview delay on blur', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });
    fireEvent.change(age, { target: { value: '30' } });
    fireEvent.change(limit, { target: { value: '200' } });
    fireEvent.submit(limit.closest('form')!);
    const dialog = await screen.findByRole('alertdialog', { name: 'Change history retention?' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 200, maxAgeDays: 30, autoCleanupIntervalHours: 1 },
    });
    const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
    const applyBtn = within(dialog).getByRole('button', { name: 'Apply & Remove' });
    expect(document.activeElement).toBe(applyBtn);
    // Moving focus to Cancel and pressing Enter cancels cleanly without calling records_cleanup_apply.
    cancel.focus();
    fireEvent.keyDown(cancel, { key: 'Enter', code: 'Enter' });
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // Switching to Clipboard settings and editing hover preview delay flushes immediately on blur.
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const autoPreview = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Auto-open Preview' });
    fireEvent.click(autoPreview);
    await waitFor(() => expect(autoPreview.checked).toBe(true));
    const delay = screen.getByRole<HTMLInputElement>('textbox', { name: 'Preview Delay' });
    fireEvent.change(delay, { target: { value: '320' } });
    fireEvent.blur(delay);
    await waitFor(() => expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 320 }));
  });

  it('flushes retention draft on group blur, omits misleading Enter hint on policy-change confirm, handles proxy edit-then-checkbox atomically, and surfaces storageUnavailable', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });

    // Editing Age and leaving the retention group flushes immediately without waiting 2s.
    fireEvent.change(age, { target: { value: '45' } });
    fireEvent.blur(age, { relatedTarget: document.body });
    const dialog = await screen.findByRole('alertdialog', { name: 'Change history retention?' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 500, maxAgeDays: 45, autoCleanupIntervalHours: 1 },
    });
    // Policy-change confirm button holds initial focus and matches its Enter keycap.
    const applyBtn = within(dialog).getByRole('button', { name: 'Apply & Remove' });
    expect(document.activeElement).toBe(applyBtn);
    expect(applyBtn.textContent).toBe('Apply & Remove↵');
    expect(applyBtn.getAttribute('aria-keyshortcuts')).toBe('Enter');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // Pressing Escape on one invalid field still reschedules sibling valid draft auto-save.
    vi.useFakeTimers();
    try {
      fireEvent.change(age, { target: { value: '60' } });
      fireEvent.change(limit, { target: { value: 'bad' } });
      fireEvent.keyDown(limit, { key: 'Escape' });
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
        policy: { limit: 500, maxAgeDays: 60, autoCleanupIntervalHours: 1 },
      });
    } finally {
      vi.useRealTimers();
    }
    const dialog2 = await screen.findByRole('alertdialog', { name: 'Change history retention?' });
    fireEvent.click(within(dialog2).getByRole('button', { name: 'Cancel' }));

    // Network proxy: toggling on expands inputs, then typing host/port and submitting sends one atomic patch.
    fireEvent.click(screen.getByRole('button', { name: 'Network' }));
    const proxyCheckbox = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Use Custom Proxy' });
    fireEvent.click(proxyCheckbox);
    const proxyHost = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Host' });
    const proxyPort = screen.getByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    fireEvent.change(proxyHost, { target: { value: '127.0.0.1' } });
    fireEvent.change(proxyPort, { target: { value: '7890' } });
    fireEvent.blur(proxyPort, { relatedTarget: proxyCheckbox });
    expect(calls('translation_preferences_set')).toHaveLength(0);
    fireEvent.keyDown(proxyPort, { key: 'Enter' });
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyEnabled: true,
      proxyUrl: 'http://127.0.0.1:7890',
    }));

    // When storageError is active, Network, Translation, Clipboard, and Backup show "Storage unavailable" instead of "Not available on this platform yet".
    await emit('storage_error', 'storage_unavailable');
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(4);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(4);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(3);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    // Even under storageError, Storage Location paths remain readable and Open Folder / Open Log Folder stay enabled for troubleshooting.
    const openLog = screen.getByRole<HTMLButtonElement>('button', { name: 'Open Log Folder' });
    const changeDir = screen.getByRole<HTMLButtonElement>('button', { name: 'Change Folder' });
    expect(openLog.disabled).toBe(false);
    expect(changeDir.disabled).toBe(true);
  });

  it('handles WKWebView null-relatedTarget clicks on proxy checkbox and ignore toggle, flushes auto-save on settings_before_close, and focuses Manual Cleanup checkbox for Enter', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    // WKWebView null relatedTarget on clicking Manual Cleanup does not trigger premature retention preview.
    const manualBtn = screen.getByRole('button', { name: 'Manual Cleanup' });
    fireEvent.change(age, { target: { value: '21' } });
    fireEvent.mouseDown(manualBtn);
    fireEvent.blur(age, { relatedTarget: null });
    fireEvent.click(manualBtn);
    const manualDialog = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({ policy: null });
    const ordinaryBox = within(manualDialog).getByRole<HTMLInputElement>('checkbox', { name: /Ordinary records/ });
    // Manual Cleanup focuses the first enabled category checkbox so keyboard users can Space -> Enter directly.
    expect(document.activeElement).toBe(ordinaryBox);
    fireEvent.click(ordinaryBox);
    expect(document.activeElement).toBe(ordinaryBox);
    fireEvent.click(within(manualDialog).getByRole('button', { name: 'Cancel' }));

    // settings_before_close flushes valid retention change and blocks closing when destructive confirmation opens.
    await emit('settings_before_close', undefined);
    const retentionDialog = await screen.findByRole('alertdialog', { name: 'Change history retention?' });
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));
    // Modified Enter must not apply; Escape cancels cleanly.
    fireEvent.keyDown(retentionDialog, { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    fireEvent.keyDown(retentionDialog, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // Switching sidebar page while a destructive retention draft is pending stays on Storage and opens confirmation.
    fireEvent.change(age, { target: { value: '14' } });
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    const blockedSwitchDialog = await screen.findByRole('alertdialog', { name: 'Change history retention?' });
    expect(screen.getByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();
    fireEvent.click(within(blockedSwitchDialog).getByRole('button', { name: 'Cancel' }));

    // In-flight Enter -> immediate settings_before_close awaits the pending preview instead of prematurely closing.
    let resolveInFlightPreview!: (value: unknown) => void;
    const prevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_cleanup_preview') {
        return new Promise((resolve) => { resolveInFlightPreview = resolve; });
      }
      return prevInvoke(name, args);
    });
    const closeCallsBefore = calls('settings_close_complete').length;
    fireEvent.change(age, { target: { value: '7' } });
    fireEvent.submit(age.closest('form')!);
    await emit('settings_before_close', undefined);
    expect(calls('settings_close_complete')).toHaveLength(closeCallsBefore);
    await act(async () => { resolveInFlightPreview({ count: 2, token: 'inflight-tok' }); });
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));
    bridge.invoke.mockImplementation(prevInvoke);
    fireEvent.click(within(screen.getByRole('alertdialog')).getByRole('button', { name: 'Cancel' }));

    // Network proxy: toggling on, filling host/port, and disabling via WKWebView null-relatedTarget click does not fire a premature save.
    fireEvent.click(screen.getByRole('button', { name: 'Network' }));
    const proxyCheckbox = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Use Custom Proxy' });
    fireEvent.click(proxyCheckbox);
    const proxyHost = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Host' });
    const proxyPort = screen.getByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    fireEvent.change(proxyHost, { target: { value: '127.0.0.1' } });
    fireEvent.change(proxyPort, { target: { value: '8088' } });
    fireEvent.keyDown(proxyPort, { key: 'Enter' });
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyEnabled: true,
      proxyUrl: 'http://127.0.0.1:8088',
    }));
    // WKWebView null relatedTarget on checkbox click saves edit + disable atomically in one call.
    fireEvent.change(proxyPort, { target: { value: '8090' } });
    const savesBeforeDisable = calls('translation_preferences_set').length;
    fireEvent.mouseDown(proxyCheckbox);
    fireEvent.blur(proxyPort, { relatedTarget: null });
    fireEvent.click(proxyCheckbox);
    await waitFor(() => expect(calls('translation_preferences_set')).toHaveLength(savesBeforeDisable + 1));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyEnabled: false,
      proxyUrl: 'http://127.0.0.1:8090',
    });

    // Re-enable and verify settings_before_close flushes pending proxy URL draft cleanly and allows closing.
    fireEvent.click(proxyCheckbox);
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(true));
    const reopenedPort = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    fireEvent.change(reopenedPort, { target: { value: '9099' } });
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ proxyUrl: 'http://127.0.0.1:9099' }));
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: true }));

    // Hovering SettingHintTip while editing a Storage input and pressing Escape closes the tooltip without stealing focus or triggering blur preview.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const storageAge = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    act(() => storageAge.focus());
    fireEvent.change(storageAge, { target: { value: '12' } });
    const dataDirTip = screen.getByRole('button', { name: 'Data Directory info' });
    const previewsBeforeTip = calls('records_cleanup_preview').length;
    fireEvent.mouseEnter(dataDirTip);
    expect(screen.getByRole('tooltip')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('tooltip')).toBeNull();
    expect(document.activeElement).toBe(storageAge);
    expect(calls('records_cleanup_preview')).toHaveLength(previewsBeforeTip);
    fireEvent.keyDown(storageAge, { key: 'Escape', code: 'Escape' });

    // Encrypted backup unlock failure preserves focus on password input via readOnly instead of disabled.
    const backupPrevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'backup_import_pick') return Promise.resolve({ token: 'tok-enc', fileName: 'secret.namibak', encrypted: true, summary: null });
      if (name === 'backup_import_unlock') return Promise.reject('backup_wrong_password');
      return backupPrevInvoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Import Backup' }));
    const unlockInput = await screen.findByLabelText<HTMLInputElement>('Backup Password');
    fireEvent.change(unlockInput, { target: { value: 'wrong-pass' } });
    fireEvent.submit(unlockInput.closest('form')!);
    expect((await screen.findByRole('alert')).textContent).toContain('Incorrect password');
    expect(unlockInput.disabled).toBe(false);
    expect(document.activeElement).toBe(unlockInput);
    fireEvent.click(within(screen.getByRole('dialog', { name: 'Unlock Encrypted Backup' })).getByRole('button', { name: 'Cancel' }));
    bridge.invoke.mockImplementation(backupPrevInvoke);

    // Clipboard ignore rule inline edit: blurring into sibling Text Patterns '+' saves without yanking focus or closing Text Patterns;
    // clicking same-row '+' saves the modified chip instead of discarding it.
    let pasteboardTypes = ['com.agilebits.onepassword', 'com.typeit4me.clipping'];
    const clipPrevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({ excludedApps: [], ignoredPasteboardTypes: [...pasteboardTypes], ignoredRegexps: [], ignoreSecrets: false, pasteAsPlainText: false });
      }
      if (name === 'clipboard_ignored_type_update') {
        const { oldPasteboardType, newPasteboardType } = args as { oldPasteboardType: string; newPasteboardType: string };
        pasteboardTypes = pasteboardTypes.map((entry) => entry === oldPasteboardType ? newPasteboardType : entry);
        return Promise.resolve([...pasteboardTypes]);
      }
      return clipPrevInvoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    const typeChip = await screen.findByRole('button', { name: 'Edit com.agilebits.onepassword' });
    fireEvent.click(typeChip);
    const chipEditor = screen.getByRole<HTMLInputElement>('textbox', { name: 'Edit com.agilebits.onepassword' });
    fireEvent.change(chipEditor, { target: { value: 'com.agilebits.onepassword7' } });
    const addPatternBtn = screen.getByRole('button', { name: 'Add Text Pattern' });
    fireEvent.click(addPatternBtn);
    const patternInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Text Patterns' });
    fireEvent.blur(chipEditor, { relatedTarget: patternInput });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Edit com.agilebits.onepassword7' })).toBeTruthy());
    expect(screen.getByRole('textbox', { name: 'Text Patterns' })).toBe(patternInput);
    expect(document.activeElement).toBe(patternInput);

    // Editing chip A and directly clicking sibling chip B saves A and opens B in one click without racing blur.
    fireEvent.click(screen.getByRole('button', { name: 'Edit com.agilebits.onepassword7' }));
    const chipEditorA = screen.getByRole<HTMLInputElement>('textbox', { name: 'Edit com.agilebits.onepassword7' });
    fireEvent.change(chipEditorA, { target: { value: 'com.agilebits.onepassword9' } });
    const siblingChipB = screen.getByRole('button', { name: 'Edit com.typeit4me.clipping' });
    const downB = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
    siblingChipB.dispatchEvent(downB);
    expect(downB.defaultPrevented).toBe(true);
    fireEvent.click(siblingChipB);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Edit com.agilebits.onepassword9' })).toBeTruthy());
    expect(await screen.findByRole('textbox', { name: 'Edit com.typeit4me.clipping' })).toBeTruthy();

    // Same-row '+' saves unsaved inline chip edit before opening Pasteboard Types composer.
    const chipEditorB = screen.getByRole<HTMLInputElement>('textbox', { name: 'Edit com.typeit4me.clipping' });
    fireEvent.change(chipEditorB, { target: { value: 'com.typeit4me.clipping2' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add Pasteboard Type' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Edit com.typeit4me.clipping2' })).toBeTruthy());
    expect(await screen.findByRole('textbox', { name: 'Pasteboard Types' })).toBeTruthy();
    bridge.invoke.mockImplementation(clipPrevInvoke);
  });

  it('configures max text and image capture sizes with bounds, keyboard stepping, auto-save, flush, and error handling', async () => {
    const savedLimits = { maxTextSizeMb: 4, maxImageSizeMb: 32 };
    let failNextSave = false;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          ignoreSecrets: false,
          pasteAsPlainText: false,
          maxTextSizeMb: savedLimits.maxTextSizeMb,
          maxImageSizeMb: savedLimits.maxImageSizeMb,
        });
      }
      if (name === 'clipboard_capture_limits_set') {
        if (failNextSave) {
          failNextSave = false;
          return Promise.reject('storage_unavailable');
        }
        const patch = args as { maxTextSizeMb?: number; maxImageSizeMb?: number };
        if (patch.maxTextSizeMb !== undefined) savedLimits.maxTextSizeMb = patch.maxTextSizeMb;
        if (patch.maxImageSizeMb !== undefined) savedLimits.maxImageSizeMb = patch.maxImageSizeMb;
        return Promise.resolve();
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const textInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Max Text Capture Size' });
    const imageInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max Image Capture Size' });
    expect(textInput.value).toBe('4');
    expect(imageInput.value).toBe('32');

    // Out-of-range values (including 0) mark aria-invalid and revert on blur/Escape without saving.
    fireEvent.change(textInput, { target: { value: '0' } });
    expect(textInput.getAttribute('aria-invalid')).toBe('true');
    fireEvent.keyDown(textInput, { key: 'Enter' });
    expect(calls('clipboard_capture_limits_set')).toHaveLength(0);
    fireEvent.change(textInput, { target: { value: '17' } });
    expect(textInput.getAttribute('aria-invalid')).toBe('true');
    fireEvent.blur(textInput);
    expect(textInput.value).toBe('4');
    expect(calls('clipboard_capture_limits_set')).toHaveLength(0);

    fireEvent.change(imageInput, { target: { value: '0' } });
    expect(imageInput.getAttribute('aria-invalid')).toBe('true');
    fireEvent.change(imageInput, { target: { value: '65' } });
    expect(imageInput.getAttribute('aria-invalid')).toBe('true');
    fireEvent.keyDown(imageInput, { key: 'Escape' });
    expect(imageInput.value).toBe('32');
    expect(imageInput.getAttribute('aria-invalid')).toBeNull();

    // Enter saves valid text limit immediately, including lower bound 1 MB.
    fireEvent.change(textInput, { target: { value: '1' } });
    fireEvent.keyDown(textInput, { key: 'Enter' });
    await waitFor(() => expect(calls('clipboard_capture_limits_set').at(-1)?.[1]).toEqual({ maxTextSizeMb: 1 }));
    expect(textInput.value).toBe('1');

    // Arrow keys step by 1 clamped to [1, max], Shift + Arrow does not step by 10, and valid edits auto-save after 2s.
    vi.useFakeTimers();
    try {
      fireEvent.keyDown(textInput, { key: 'ArrowDown' });
      expect(textInput.value).toBe('1');
      fireEvent.keyDown(textInput, { key: 'ArrowUp', shiftKey: true });
      expect(textInput.value).toBe('1');
      fireEvent.keyDown(textInput, { key: 'ArrowUp' });
      expect(textInput.value).toBe('2');
      fireEvent.change(textInput, { target: { value: '16' } });
      fireEvent.keyDown(textInput, { key: 'ArrowUp' });
      expect(textInput.value).toBe('16');
      fireEvent.keyDown(imageInput, { key: 'ArrowDown', shiftKey: true });
      expect(imageInput.value).toBe('32');
      fireEvent.keyDown(imageInput, { key: 'ArrowDown' });
      expect(imageInput.value).toBe('31');
      fireEvent.keyDown(imageInput, { key: 'ArrowUp' });
      expect(imageInput.value).toBe('32');
      fireEvent.keyDown(imageInput, { key: 'ArrowDown' });
      expect(imageInput.value).toBe('31');
      await act(async () => { vi.advanceTimersByTime(2000); });
    } finally {
      vi.useRealTimers();
    }
    await waitFor(() => expect(savedLimits).toEqual({ maxTextSizeMb: 16, maxImageSizeMb: 31 }));

    // Switching pages flushes pending valid edits via registerSettingsFlush.
    fireEvent.change(imageInput, { target: { value: '1' } });
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    await waitFor(() => expect(savedLimits.maxImageSizeMb).toBe(1));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();

    // Switching back to Clipboard shows the saved 1 MB value and surfaces save errors cleanly.
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const reloadedImage = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Max Image Capture Size' });
    expect(reloadedImage.value).toBe('1');
    failNextSave = true;
    fireEvent.change(reloadedImage, { target: { value: '12' } });
    fireEvent.blur(reloadedImage);
    expect((await screen.findByRole('alert')).textContent).toContain('Couldn’t save the change');
    expect(reloadedImage.value).toBe('12');
    fireEvent.keyDown(reloadedImage, { key: 'Escape' });
    expect(reloadedImage.value).toBe('1');
  });

  it('localizes capture size labels and two-line help copy in zh-CN and disables inputs when clipboard capture is unavailable', async () => {
    bridge.snapshot.locale = 'zh-CN';
    bridge.snapshot.capabilities.clipboardWrite = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: '剪贴板' }));
    expect(screen.getByText('文本最大收录大小')).toBeTruthy();
    expect(screen.getByText('图片最大收录大小')).toBeTruthy();
    expect(screen.queryByRole('textbox', { name: '文本最大收录大小' })).toBeNull();
    expect(screen.queryByRole('textbox', { name: '图片最大收录大小' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '文本最大收录大小 说明' }));
    const textLines = Array.from(screen.getByRole('tooltip').querySelectorAll('.clipboard-tip-lines > div')).map((node) => node.textContent);
    expect(textLines).toEqual([
      '纯文本超限不进入历史，HTML 或 RTF 超限降级为纯文本。',
      '约束范围 1–16 MB。',
    ]);
    fireEvent.click(screen.getByRole('button', { name: '图片最大收录大小 说明' }));
    const imageLines = Array.from(screen.getByRole('tooltip').querySelectorAll('.clipboard-tip-lines > div')).map((node) => node.textContent);
    expect(imageLines).toEqual([
      '剪贴板图片超过此大小时不会进入历史，本地文件路径不受影响。',
      '约束范围 1–64 MB。',
    ]);
  });

  it('prevents stale records_storage_info from overwriting newer records_storage_changed updates (S2)', async () => {
    let resolveSlowStorage!: (value: unknown) => void;
    let infoCalls = 0;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        infoCalls += 1;
        if (infoCalls === 1) {
          return new Promise((resolve) => { resolveSlowStorage = resolve; });
        }
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await waitFor(() => expect(infoCalls).toBe(1));

    // A live storage update arrives before the slow initial records_storage_info resolves.
    await emit('records_storage_changed', {
      bytes: 120_000,
      breakdown: {
        text: { bytes: 80_000, count: 2 },
        image: { bytes: 40_000, count: 1 },
        files: { bytes: 0, count: 0 },
      },
    });
    await act(async () => {
      resolveSlowStorage({
        bytes: 9_800_000,
        limit: 250,
        maxAgeDays: 14,
        autoCleanupIntervalHours: 2,
        breakdown: {
          text: { bytes: 9_800_000, count: 99 },
          image: { bytes: 0, count: 0 },
          files: { bytes: 0, count: 0 },
        },
      });
    });

    // Fresh bytes from records_storage_changed win while policy fields from records_storage_info still hydrate.
    expect(await screen.findByText('120 KB')).toBeTruthy();
    expect(screen.getByText('80 KB')).toBeTruthy();
    expect(screen.queryByText('9.8 MB')).toBeNull();
    expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' }).value).toBe('250');
  });

  it('preserves backup busy state across tab switches and blocks closing while a heavy storage task runs (S5)', async () => {
    let resolveExport!: (value: unknown) => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'backup_export') {
        return new Promise((resolve) => { resolveExport = resolve; });
      }
      return baseInvoke(name, args);
    });

    await openStorageSettings();
    fireEvent.click(screen.getByRole('button', { name: 'Export Backup' }));
    const dialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Export' }));
    await waitFor(() => expect(calls('backup_export')).toHaveLength(1));

    // Switch away to General while backup export is still running.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();

    // Closing Settings while on General tab is still blocked until the heavy task finishes.
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));

    // Returning to Storage still displays Exporting… and prevents re-entry.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const exportingBtn = await screen.findByRole('button', { name: 'Exporting…' });
    expect(exportingBtn.getAttribute('aria-disabled')).toBe('true');
    fireEvent.click(exportingBtn);
    expect(calls('backup_export')).toHaveLength(1);

    // Once export resolves, status is shown and closing is permitted again.
    await act(async () => {
      resolveExport({ exportedAt: '2026-12-01T00:00:00Z', clipboardCount: 12, imageCount: 3, fileSize: 4096 });
    });
    expect(await screen.findByRole('status')).toBeTruthy();
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: true }));
  });

  it('trims retention drafts and supports plain Arrow stepping (without Shift+Arrow step-10) on retention and preview delay inputs (S12)', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });
    const storageLimit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Storage Limit' });
    const interval = screen.getByRole<HTMLInputElement>('textbox', { name: 'Auto Cleanup Interval' });

    // Whitespace-padded retention values are accepted instead of marked invalid.
    fireEvent.change(age, { target: { value: ' 30 ' } });
    expect(age.getAttribute('aria-invalid')).toBeNull();
    fireEvent.submit(age.closest('form')!);
    await waitFor(() => expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 500, maxAgeDays: 30, autoCleanupIntervalHours: 1 },
    }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Change history retention?' });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));

    // Plain ArrowUp / ArrowDown step by 1 within bounds; Shift+Arrow does not step by 10.
    fireEvent.keyDown(limit, { key: 'ArrowUp', shiftKey: true });
    expect(limit.value).toBe('500');
    fireEvent.keyDown(limit, { key: 'ArrowUp' });
    expect(limit.value).toBe('501');
    fireEvent.keyDown(limit, { key: 'ArrowDown' });
    expect(limit.value).toBe('500');
    fireEvent.keyDown(limit, { key: 'Escape' });

    fireEvent.keyDown(storageLimit, { key: 'ArrowUp', shiftKey: true });
    expect(storageLimit.value).toBe('0');
    fireEvent.keyDown(storageLimit, { key: 'ArrowUp' });
    expect(storageLimit.value).toBe('1');
    fireEvent.keyDown(storageLimit, { key: 'Escape' });

    fireEvent.keyDown(interval, { key: 'ArrowUp' });
    expect(interval.value).toBe('2');
    fireEvent.keyDown(interval, { key: 'Escape' });

    // Hover preview delay on Clipboard page also supports plain Arrow stepping without Shift+Arrow step-10.
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const autoPreview = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Auto-open Preview' });
    if (!autoPreview.checked) fireEvent.click(autoPreview);
    const delay = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Preview Delay' });
    await waitFor(() => expect(delay.disabled).toBe(false));
    fireEvent.keyDown(delay, { key: 'ArrowUp', shiftKey: true });
    expect(delay.value).toBe('1000');
    fireEvent.keyDown(delay, { key: 'ArrowUp' });
    expect(delay.value).toBe('1001');
    fireEvent.keyDown(delay, { key: 'ArrowDown' });
    expect(delay.value).toBe('1000');
    fireEvent.keyDown(delay, { key: 'Escape' });
  });

  it('keeps input focus on hint tip clicks (S6), preserves newer drafts during async saves (S7), and resolves proxy draft on disable (S9)', async () => {
    bridge.snapshot.translationPreferences.proxyEnabled = true;
    bridge.snapshot.translationPreferences.proxyUrl = 'http://127.0.0.1:7890';
    let resolveHeightSave!: () => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_image_height_set') {
        return new Promise<void>((resolve) => { resolveHeightSave = resolve; });
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const heightInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Image Height' });
    act(() => heightInput.focus());
    fireEvent.change(heightInput, { target: { value: '999' } }); // out-of-range draft

    // S6: Clicking the info tip button prevents mousedown focus steal so out-of-range draft is NOT reset by blur.
    const hintBtn = screen.getByRole('button', { name: 'Image Height info' });
    const mouseDownNotCanceled = fireEvent.mouseDown(hintBtn);
    expect(mouseDownNotCanceled).toBe(false);
    fireEvent.click(hintBtn);
    expect(screen.getByRole('tooltip')).toBeTruthy();
    expect(document.activeElement).toBe(heightInput);
    expect(heightInput.value).toBe('999');

    // S7: Typing a new draft while an earlier save is in flight is NOT overwritten when the first save resolves.
    fireEvent.change(heightInput, { target: { value: '100' } });
    fireEvent.keyDown(heightInput, { key: 'Enter' });
    await waitFor(() => expect(calls('records_image_height_set')).toHaveLength(1));
    fireEvent.change(heightInput, { target: { value: '12' } }); // in-progress edit while 100 is saving
    await act(async () => { resolveHeightSave(); });
    expect(heightInput.value).toBe('12');
    fireEvent.keyDown(heightInput, { key: 'Escape' });

    // S9: Unchecking Use Custom Proxy with a modified valid port saves both atomically and clears draft (no late save on page switch).
    fireEvent.click(screen.getByRole('button', { name: 'Network' }));
    const proxyPort = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    const proxyToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Use Custom Proxy' });
    expect(proxyToggle.checked).toBe(true);
    fireEvent.change(proxyPort, { target: { value: '8888' } });
    fireEvent.mouseDown(proxyToggle);
    fireEvent.click(proxyToggle);
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyEnabled: false,
      proxyUrl: 'http://127.0.0.1:8888',
    }));
    const savesBeforeSwitch = calls('translation_preferences_set').length;
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    await screen.findByRole('heading', { level: 1, name: 'General' });
    expect(calls('translation_preferences_set')).toHaveLength(savesBeforeSwitch);

    // S7/S9: Proxy async save completion preserves a newer in-progress draft edited while saving.
    fireEvent.click(screen.getByRole('button', { name: 'Network' }));
    const proxyToggle2 = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Use Custom Proxy' });
    fireEvent.click(proxyToggle2);
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(true));
    const savesBeforeAsyncEdit = calls('translation_preferences_set').length;
    let resolveProxySave!: () => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_preferences_set') {
        return new Promise<void>((resolve) => {
          resolveProxySave = () => {
            void baseInvoke(name, args);
            resolve();
          };
        });
      }
      return baseInvoke(name, args);
    });
    const proxyPort2 = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    fireEvent.change(proxyPort2, { target: { value: '7777' } });
    fireEvent.submit(proxyPort2.closest('form')!);
    await waitFor(() => expect(calls('translation_preferences_set')).toHaveLength(savesBeforeAsyncEdit + 1));
    fireEvent.change(proxyPort2, { target: { value: '9999' } });
    await act(async () => { resolveProxySave(); });
    expect(proxyPort2.value).toBe('9999');
  });

  it('blocks closing during manual cleanup preview on Storage tab and preserves cleanup error feedback across tab switches (S5)', async () => {
    await openStorageSettings();
    let resolvePreview!: (value: unknown) => void;
    let rejectApply!: (reason: unknown) => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_cleanup_preview') {
        return new Promise((resolve) => { resolvePreview = resolve; });
      }
      if (name === 'records_cleanup_apply') {
        return new Promise((_, reject) => { rejectApply = reject; });
      }
      return baseInvoke(name, args);
    });

    fireEvent.click(screen.getByRole('button', { name: 'Manual Cleanup' }));
    await waitFor(() => expect(calls('records_cleanup_preview')).toHaveLength(1));

    // Manual cleanup preview while still on Storage tab must block window close instead of destroying mid-flight.
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));

    await act(async () => {
      resolvePreview({ count: 3, token: 'a'.repeat(64), categories: [3, 0, 0] });
    });
    const dialog = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    fireEvent.click(within(dialog).getByRole('checkbox', { name: /^Ordinary/ }));
    fireEvent.click(within(dialog).getByRole('button', { name: 'Clean Up' }));
    await waitFor(() => expect(calls('records_cleanup_apply')).toHaveLength(1));

    // Switch to General while cleanup apply fails, then return to Storage -> failure alert must still be visible.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    await act(async () => { rejectApply('clipboard_cleanup_failed'); });
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(await screen.findByRole('alert')).toBeTruthy();
  });

  it('displays cache row and 4th usage bar segment and updates live on records_storage_changed', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return {
          bytes: 16_000,
          cacheBytes: 12_000,
          limit: 500,
          autoCleanupIntervalHours: 1,
          breakdown: {
            text: { bytes: 1_500, count: 12 },
            image: { bytes: 2_000, count: 2 },
            files: { bytes: 500, count: 1 },
          },
        };
      }
      return invoke(name, args);
    });

    // Reload storage page by toggling tabs so the new mock response hydrates.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));

    const usageRegion = await screen.findByRole('region', { name: 'Storage Usage' });
    await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('16 KB'));
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(4);
    expect(usageRegion.querySelector('.storage-usage-segment[data-kind="cache"]')).toBeTruthy();
    const cacheRow = usageRegion.querySelector('.storage-usage-row[data-storage-kind="cache"]')!;
    expect(cacheRow).toBeTruthy();
    expect(cacheRow.querySelector('.storage-usage-count')).toBeNull();
    expect(cacheRow.querySelector('.storage-usage-size')?.textContent).toBe('12 KB');

    // Live storage event with cleared cacheBytes updates total and removes the 4th segment.
    await emit('records_storage_changed', {
      bytes: 4_000,
      cacheBytes: 0,
      breakdown: {
        text: { bytes: 1_500, count: 12 },
        image: { bytes: 2_000, count: 2 },
        files: { bytes: 500, count: 1 },
      },
    });
    await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB'));
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(3);
    expect(cacheRow.querySelector('.storage-usage-size')?.textContent).toBe('0 B');
  });

  it('supports cache-only cleanup, combined record+cache cleanup, and disables 0 B cache checkbox in Manual Cleanup', async () => {
    await openStorageSettings();
    let previewCacheBytes = 0;
    let applyResponse: { removed: number; reclaimedBytes: number; cacheCleared: boolean; mediaCleanupFailed: boolean } = {
      removed: 0,
      reclaimedBytes: 12_400_000,
      cacheCleared: true,
      mediaCleanupFailed: false,
    };
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_cleanup_preview') {
        return { count: 3, token: 'c'.repeat(64), categories: [2, 1, 0], cacheBytes: previewCacheBytes };
      }
      if (name === 'records_cleanup_apply') {
        return applyResponse;
      }
      return baseInvoke(name, args);
    });

    // 1. 0 B cache disables the Cache checkbox.
    fireEvent.click(screen.getByRole('button', { name: 'Manual Cleanup' }));
    let dialog = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    const disabledCacheBox = within(dialog).getByRole<HTMLInputElement>('checkbox', { name: /^Cache/ });
    expect(disabledCacheBox.disabled).toBe(true);
    expect(within(dialog).getByText('0 B')).toBeTruthy();
    fireEvent.click(within(dialog).getByRole('button', { name: /Cancel/ }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());

    // 2. Cache-only cleanup sends categories: 0 and clearCache: true and shows cache-only toast.
    previewCacheBytes = 12_400_000;
    fireEvent.click(screen.getByRole('button', { name: 'Manual Cleanup' }));
    dialog = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    const cacheBox = within(dialog).getByRole<HTMLInputElement>('checkbox', { name: /^Cache/ });
    expect(cacheBox.disabled).toBe(false);
    expect(within(dialog).getByText('12.4 MB')).toBeTruthy();
    const cleanBtn = within(dialog).getByRole<HTMLButtonElement>('button', { name: /Clean Up/ });
    expect(cleanBtn.disabled).toBe(true);
    fireEvent.click(cacheBox);
    expect(cleanBtn.disabled).toBe(false);
    fireEvent.click(cleanBtn);

    await waitFor(() => expect(calls('records_cleanup_apply')).toHaveLength(1));
    expect(calls('records_cleanup_apply')[0][1]).toEqual({
      policy: null,
      categories: 0,
      clearCache: true,
      token: 'c'.repeat(64),
    });
    await waitFor(() => expect(within(screen.getByRole('region', { name: 'Storage Usage' })).getByRole('status').textContent).toBe('Cleared cache, freed ~12.4 MB'));
    expect(document.querySelector('.storage-toast')).toBeNull();

    // 3. Combined Ordinary + Cache cleanup sends both categories and clearCache: true with combined toast.
    applyResponse = {
      removed: 2,
      reclaimedBytes: 14_000_000,
      cacheCleared: true,
      mediaCleanupFailed: false,
    };
    fireEvent.click(screen.getByRole('button', { name: 'Manual Cleanup' }));
    dialog = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    fireEvent.click(within(dialog).getByRole('checkbox', { name: /^Ordinary/ }));
    fireEvent.click(within(dialog).getByRole('checkbox', { name: /^Cache/ }));
    fireEvent.click(within(dialog).getByRole('button', { name: /Clean Up/ }));

    await waitFor(() => expect(calls('records_cleanup_apply')).toHaveLength(2));
    expect(calls('records_cleanup_apply')[1][1]).toEqual({
      policy: null,
      categories: 1,
      clearCache: true,
      token: 'c'.repeat(64),
    });
    await waitFor(() => expect(within(screen.getByRole('region', { name: 'Storage Usage' })).getByRole('status').textContent).toBe('Cleaned up 2 items and cache, freed ~14 MB'));
    expect(document.querySelector('.storage-toast')).toBeNull();
  });

  it('shows top-edge ActivityBeam on SettingsDialog during backup/cleanup without duplicating the main window beam and resumes on tab switch', async () => {
    await openSettings();
    let resolveStorageInfo!: (value: unknown) => void;
    let resolveExport!: (value: unknown) => void;
    let resolveCleanupApply!: (value: unknown) => void;
    let deferStorageInfo = true;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_storage_info' && deferStorageInfo) {
        deferStorageInfo = false;
        return new Promise((resolve) => { resolveStorageInfo = resolve; });
      }
      if (name === 'backup_export') {
        return new Promise((resolve) => { resolveExport = resolve; });
      }
      if (name === 'records_cleanup_preview') {
        return Promise.resolve({ count: 3, token: 'd'.repeat(64), categories: [3, 0, 0], cacheBytes: 0 });
      }
      if (name === 'records_cleanup_apply') {
        return new Promise((resolve) => { resolveCleanupApply = resolve; });
      }
      return baseInvoke(name, args);
    });

    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await waitFor(() => expect(calls('records_storage_info')).toHaveLength(1));

    // 1. Slow storage stats load activates the main settings window ActivityBeam.
    const mainBeam = () => document.querySelector('main.app-surface > .activity-beam');
    expect(mainBeam()?.getAttribute('role')).toBe('progressbar');
    await act(async () => {
      resolveStorageInfo({ bytes: 1024, limit: 500, autoCleanupIntervalHours: 1 });
    });
    await waitFor(() => expect(mainBeam()?.getAttribute('role') ?? null).toBeNull());

    // 2. Manual cleanup dialog owns the top-edge ActivityBeam during apply and suppresses the background window beam.
    fireEvent.click(screen.getByRole('button', { name: 'Manual Cleanup' }));
    const cleanupDialog = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    fireEvent.click(within(cleanupDialog).getByRole('checkbox', { name: /^Ordinary/ }));
    fireEvent.click(within(cleanupDialog).getByRole('button', { name: /Clean Up/ }));
    await waitFor(() => expect(calls('records_cleanup_apply')).toHaveLength(1));
    expect(within(cleanupDialog).getByRole('progressbar')).toBeTruthy();
    expect(mainBeam()?.getAttribute('role') ?? null).toBeNull();
    await act(async () => {
      resolveCleanupApply({ removed: 3, reclaimedBytes: 1024, cacheCleared: false, mediaCleanupFailed: false });
    });
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    await waitFor(() => expect(mainBeam()?.getAttribute('role') ?? null).toBeNull());

    // 3. Backup export dialog owns the beam while open, and switching tabs hands the beam cleanly back to the main window.
    fireEvent.click(screen.getByRole('button', { name: 'Export Backup' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    fireEvent.click(within(exportDialog).getByRole('button', { name: 'Export' }));
    await waitFor(() => expect(calls('backup_export')).toHaveLength(1));
    expect(within(exportDialog).getByRole('progressbar')).toBeTruthy();
    expect(mainBeam()?.getAttribute('role') ?? null).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    await waitFor(() => expect(mainBeam()?.getAttribute('role')).toBe('progressbar'));

    await act(async () => {
      resolveExport({ exportedAt: '2026-12-04T00:00:00Z', clipboardCount: 1, imageCount: 0, fileSize: 512 });
    });
    await waitFor(() => expect(mainBeam()?.getAttribute('role') ?? null).toBeNull());
  });

  it('shows accessible range alerts and blur restore explanations for capture size limits and storage retention fields (UX-06)', async () => {
    await openSettings();
    const textInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max Text Capture Size' });
    const imageInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max Image Capture Size' });
    vi.useFakeTimers();
    try {
      // CaptureSizeLimitRow: out-of-range text size shows role="alert" + aria-describedby, blur explains restore + clears after timeout.
      fireEvent.change(textInput, { target: { value: '17' } });
      expect(textInput.getAttribute('aria-invalid')).toBe('true');
      const textAlert = screen.getByRole('alert');
      expect(textInput.getAttribute('aria-describedby')).toBe(textAlert.id);
      expect(textAlert.textContent).toBe('Enter a number from 1 to 16.');
      fireEvent.blur(textInput);
      expect(textInput.value).toBe('4');
      expect(textInput.getAttribute('aria-invalid')).toBeNull();
      const textRestored = screen.getByRole('status');
      expect(textInput.getAttribute('aria-describedby')).toBe(textRestored.id);
      expect(textRestored.textContent).toBe('Restored previous value (allowed: 1–16).');
      await act(async () => { await vi.advanceTimersByTimeAsync(4000); });
      expect(screen.queryByRole('status')).toBeNull();
      expect(textInput.getAttribute('aria-describedby')).toBeNull();

      // Non-numeric image size shows role="alert" and clears on next valid edit.
      fireEvent.change(imageInput, { target: { value: 'abc' } });
      expect(screen.getByRole('alert').textContent).toBe('Enter a number from 1 to 64.');
      fireEvent.change(imageInput, { target: { value: '32' } });
      expect(screen.queryByRole('alert')).toBeNull();
      expect(imageInput.getAttribute('aria-describedby')).toBeNull();
    } finally {
      vi.useRealTimers();
    }

    // Storage retention & interval fields: invalid range shows role="alert" + aria-describedby, blur keeps restored explanation across sibling focus.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const age = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });
    const storageLimit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Storage Limit' });
    const interval = screen.getByRole<HTMLInputElement>('textbox', { name: 'Auto Cleanup Interval' });

    fireEvent.change(age, { target: { value: '3651' } });
    const ageAlert = screen.getByRole('alert');
    expect(age.getAttribute('aria-describedby')).toBe(ageAlert.id);
    expect(ageAlert.textContent).toBe('Enter a number from 0 to 3,650.');

    fireEvent.blur(age, { relatedTarget: limit });
    fireEvent.focus(limit);
    expect(age.value).toBe('0');
    const ageRestored = screen.getByRole('status');
    expect(age.getAttribute('aria-describedby')).toBe(ageRestored.id);
    expect(ageRestored.textContent).toBe('Restored previous value (allowed: 0–3,650).');

    fireEvent.focus(age);
    expect(screen.queryByRole('status')).toBeNull();

    // Check remaining storage fields & zh-CN localization.
    fireEvent.change(limit, { target: { value: '1000001' } });
    expect(screen.getByRole('alert').textContent).toBe('Enter a number from 0 to 1,000,000.');
    fireEvent.keyDown(limit, { key: 'Escape' });
    expect(screen.queryByRole('alert')).toBeNull();

    fireEvent.change(storageLimit, { target: { value: '100001' } });
    expect(screen.getByRole('alert').textContent).toBe('Enter a number from 0 to 100,000.');
    fireEvent.keyDown(storageLimit, { key: 'Escape' });

    await emit('locale_changed', 'zh-CN');
    const zhInterval = screen.getByRole<HTMLInputElement>('textbox', { name: '自动清理周期' });
    fireEvent.change(zhInterval, { target: { value: '721' } });
    expect(screen.getByRole('alert').textContent).toBe('请输入 0 到 720 之间的整数。');
    fireEvent.blur(zhInterval);
    expect(zhInterval.value).toBe('1');
    expect(screen.getByRole('status').textContent).toBe('已恢复为原值（允许范围：0–720）。');
  });

  it('surfaces inline role="alert" and Retry buttons when records_storage_info or storage_location_info fails (UX-19)', async () => {
    let failStorageInfo = true;
    let failLocationInfo = true;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        if (failStorageInfo) throw 'storage_unavailable';
        return {
          bytes: 4000,
          limit: 500,
          autoCleanupIntervalHours: 1,
          breakdown: defaultBreakdown,
        };
      }
      if (name === 'storage_location_info') {
        if (failLocationInfo) throw 'storage_unavailable';
        return {
          dataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: false,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));

    const usageRegion = screen.getByRole('region', { name: 'Storage Usage' });
    const locationRegion = screen.getByRole('region', { name: 'Locations & Logs' });

    const usageAlert = await within(usageRegion).findByRole('alert');
    expect(usageAlert.textContent).toContain('The operation did not complete. Please try again.');
    const locationAlert = await within(locationRegion).findByRole('alert');
    expect(locationAlert.textContent).toContain('The operation did not complete. Please try again.');

    // Retrying storage usage recovers stats and clears the usage alert without affecting location alert.
    failStorageInfo = false;
    fireEvent.click(within(usageAlert).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB'));
    expect(within(usageRegion).queryByRole('alert')).toBeNull();
    expect(within(locationRegion).getByRole('alert')).toBeTruthy();

    // Retrying storage location recovers paths and clears the location alert.
    failLocationInfo = false;
    fireEvent.click(within(locationAlert).getByRole('button', { name: 'Retry' }));
    await within(locationRegion).findByText('/Users/synthetic/Library/Application Support/dev.local.nami');
    expect(within(locationRegion).queryByRole('alert')).toBeNull();
  });

  it('configures promoteOnPaste, deleteConfirmPolicy, hide retention toggles, and single quick-paste slot count input under Display & Behavior', async () => {
    await openSettings();
    const behavior = screen.getByRole('region', { name: 'Display & Behavior' });

    // #3 Promote pasted item to top (defaults on).
    const promoteToggle = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Promote pasted item to top' });
    expect(promoteToggle.checked).toBe(true);
    fireEvent.click(promoteToggle);
    await waitFor(() => expect(promoteToggle.checked).toBe(false));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ promoteOnPaste: false });

    // #5 Delete Confirmation policy dropdown (defaults to Pinned and bookmarked only).
    const deleteTrigger = () => within(behavior).getByRole<HTMLButtonElement>('button', { name: /^Delete Confirmation:/ });
    expect(deleteTrigger().getAttribute('aria-label')).toBe('Delete Confirmation: Pinned and bookmarked only');
    fireEvent.click(deleteTrigger());
    expect(screen.getAllByRole('option').map((el) => el.textContent)).toEqual([
      'Pinned and bookmarked only',
      'Always',
      'Never',
    ]);
    fireEvent.click(screen.getByRole('option', { name: 'Always' }));
    await waitFor(() => expect(deleteTrigger().getAttribute('aria-label')).toBe('Delete Confirmation: Always'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ deleteConfirmPolicy: 'always' });
    fireEvent.click(deleteTrigger());
    fireEvent.click(screen.getByRole('option', { name: 'Never' }));
    await waitFor(() => expect(deleteTrigger().getAttribute('aria-label')).toBe('Delete Confirmation: Never'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ deleteConfirmPolicy: 'never' });

    // #8 Independent hide retention checkboxes (both default off).
    const keepSearchToggle = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Keep search query on hide' });
    const keepFilterToggle = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Keep active filter on hide' });
    expect(keepSearchToggle.checked).toBe(false);
    expect(keepFilterToggle.checked).toBe(false);
    fireEvent.click(keepSearchToggle);
    await waitFor(() => expect(keepSearchToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ keepSearchOnHide: true });
    expect(keepFilterToggle.checked).toBe(false);
    fireEvent.click(keepFilterToggle);
    await waitFor(() => expect(keepFilterToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ keepFilterOnHide: true });

    // #9 Single numeric input (0-9, default 9) without a separate enable toggle.
    expect(within(behavior).queryByRole('checkbox', { name: /Quick-Paste/i })).toBeNull();
    const quickSlots = within(behavior).getByRole<HTMLInputElement>('textbox', { name: 'Quick-Paste Numeric Slots' });
    expect(quickSlots.value).toBe('9');
    expect(quickSlots.maxLength).toBe(1);

    fireEvent.change(quickSlots, { target: { value: 'a' } });
    expect(quickSlots.getAttribute('aria-invalid')).toBe('true');
    expect(within(behavior).getByRole('alert').textContent).toBe('Enter a number from 0 to 9.');
    fireEvent.blur(quickSlots);
    expect(quickSlots.value).toBe('9');
    expect(within(behavior).getByRole('status').textContent).toBe('Restored previous value (allowed: 0–9).');

    vi.useFakeTimers();
    try {
      fireEvent.change(quickSlots, { target: { value: '3' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ quickPasteSlotCount: 3 });

      fireEvent.change(quickSlots, { target: { value: '0' } });
      fireEvent.keyDown(quickSlots, { key: 'Enter' });
    } finally {
      vi.useRealTimers();
    }
    await waitFor(() => expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ quickPasteSlotCount: 0 }));

    // Verify synchronized zh-CN copy.
    await emit('locale_changed', 'zh-CN');
    expect(within(behavior).getByRole('checkbox', { name: '粘贴后置顶记录' })).toBeTruthy();
    expect(within(behavior).getByRole('button', { name: '删除前确认: 从不确认' })).toBeTruthy();
    expect(within(behavior).getByRole('checkbox', { name: '隐藏窗口时保留搜索内容' })).toBeTruthy();
    expect(within(behavior).getByRole('checkbox', { name: '隐藏窗口时保留分类筛选' })).toBeTruthy();
    expect(within(behavior).getByRole('textbox', { name: '快速回贴数字位' })).toBeTruthy();
  });

  it('gates Quick-Paste Numeric Slots input on quickPasteAvailable independently of clipboardWrite', () => {
    const view = render(
      <ClipboardReuseSettings
        t={translator('en')}
        state={{
          options: {
            excludedApps: [],
            pasteAsPlainText: false,
            promoteOnPaste: true,
            deleteConfirmPolicy: 'marked',
            keepSearchOnHide: false,
            keepFilterOnHide: false,
            quickPasteSlotCount: 9,
          },
          setOptions: vi.fn(),
          loadError: false,
          refresh: vi.fn(),
          retry: vi.fn(),
        }}
        available
        platformAvailable
        quickPasteAvailable={false}
        locale="en"
        recordsOpenFocus="list"
        imageHeight={64}
        search={defaultClipboardSearch}
        command={vi.fn()}
      />,
    );
    expect(screen.queryByRole('textbox', { name: 'Quick-Paste Numeric Slots' })).toBeNull();
    expect(screen.getByText('Not available on this platform yet')).toBeTruthy();
    view.unmount();
  });

  it('gates Quick-Paste Numeric Slots via ClipboardSettings when platform is not macOS or autoPaste is unavailable', async () => {
    bridge.snapshot.capabilities.platform = 'windows';
    bridge.snapshot.capabilities.clipboardWrite = true;
    bridge.snapshot.capabilities.autoPaste = false;
    await openSettings();
    const behavior = screen.getByRole('region', { name: 'Display & Behavior' });
    expect(within(behavior).getByRole('checkbox', { name: 'Promote pasted item to top' })).toBeTruthy();
    expect(within(behavior).queryByRole('textbox', { name: 'Quick-Paste Numeric Slots' })).toBeNull();
    expect(within(behavior).getByText('Not available on this platform yet')).toBeTruthy();
  });

  it('configures soundFeedbackEnabled and showInvisibleCharacters under Display & Behavior with capability gating and zh-CN copy', async () => {
    await openSettings();
    const behavior = screen.getByRole('region', { name: 'Display & Behavior' });

    const soundToggle = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Copy and paste sound feedback' });
    const invisibleToggle = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Show invisible characters' });
    expect(soundToggle.checked).toBe(false);
    expect(invisibleToggle.checked).toBe(false);

    fireEvent.click(soundToggle);
    await waitFor(() => expect(soundToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ soundFeedbackEnabled: true });

    fireEvent.click(invisibleToggle);
    await waitFor(() => expect(invisibleToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ showInvisibleCharacters: true });

    await emit('locale_changed', 'zh-CN');
    expect(within(behavior).getByRole<HTMLInputElement>('checkbox', { name: '拷贝与粘贴音效反馈' }).checked).toBe(true);
    expect(within(behavior).getByRole<HTMLInputElement>('checkbox', { name: '显示不可见字符' }).checked).toBe(true);
    await emit('locale_changed', 'en');
  });

  it('gates soundFeedbackEnabled on capabilities.soundFeedback while keeping showInvisibleCharacters available', async () => {
    bridge.snapshot.capabilities.soundFeedback = false;
    await openSettings();
    const behavior = screen.getByRole('region', { name: 'Display & Behavior' });
    expect(within(behavior).queryByRole('checkbox', { name: 'Copy and paste sound feedback' })).toBeNull();
    expect(within(behavior).getByText('Not available on this platform yet')).toBeTruthy();
    expect(within(behavior).getByRole('checkbox', { name: 'Show invisible characters' })).toBeTruthy();
  });

  it('omits Restore Defaults from Clipboard Recording, disables Display & Behavior reset when at defaults, and resets via SettingsDialog keyboard spec', async () => {
    const user = userEvent.setup();
    bridge.snapshot.clipboardCaptureEnabled = true;
    bridge.snapshot.clipboardRecordingTypes = { text: false, image: false, files: true };
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'search';
    bridge.snapshot.clipboardControls.imageHeight = 140;
    bridge.snapshot.clipboardControls.search = { mode: 'fuzzy', body: true, note: true, imageText: true };
    bridge.snapshot.clipboardControls.leftClickAction = 'doubleClickCopy';
    bridge.snapshot.clipboardControls.middleClickAction = 'toggleDetail';
    bridge.snapshot.clipboardControls.hoverPreviewEnabled = true;
    bridge.snapshot.clipboardControls.hoverPreviewDelayMs = 350;
    bridge.snapshot.clipboardControls.linkPreviewEnabled = false;
    bridge.snapshot.clipboardControls.promoteOnPaste = false;
    bridge.snapshot.clipboardControls.deleteConfirmPolicy = 'always';
    bridge.snapshot.clipboardControls.keepSearchOnHide = true;
    bridge.snapshot.clipboardControls.keepFilterOnHide = true;
    bridge.snapshot.clipboardControls.quickPasteSlotCount = 2;
    bridge.snapshot.clipboardControls.soundFeedbackEnabled = true;
    bridge.snapshot.clipboardControls.showInvisibleCharacters = true;

    let optionsState: {
      excludedApps: { bundleId: string; name: string }[];
      ignoredPasteboardTypes: string[];
      ignoredRegexps: string[];
      ignoreSecrets: boolean;
      pasteAsPlainText: boolean;
      leftClickAction: 'clickPaste' | 'doubleClickPaste' | 'clickCopy' | 'doubleClickCopy' | 'none';
      middleClickAction: 'paste' | 'copy' | 'toggleDetail' | 'none';
      hoverPreviewEnabled: boolean;
      hoverPreviewDelayMs: number;
      linkPreviewEnabled: boolean;
      promoteOnPaste: boolean;
      deleteConfirmPolicy: 'marked' | 'always' | 'never';
      keepSearchOnHide: boolean;
      keepFilterOnHide: boolean;
      quickPasteSlotCount: number;
      soundFeedbackEnabled: boolean;
      showInvisibleCharacters: boolean;
      maxTextSizeMb: number;
      maxImageSizeMb: number;
    } = {
      excludedApps: [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }],
      ignoredPasteboardTypes: ['com.custom.rule'],
      ignoredRegexps: ['^secret-'],
      ignoreSecrets: true,
      pasteAsPlainText: true,
      leftClickAction: 'doubleClickCopy',
      middleClickAction: 'toggleDetail',
      hoverPreviewEnabled: true,
      hoverPreviewDelayMs: 350,
      linkPreviewEnabled: false,
      promoteOnPaste: false,
      deleteConfirmPolicy: 'always',
      keepSearchOnHide: true,
      keepFilterOnHide: true,
      quickPasteSlotCount: 2,
      soundFeedbackEnabled: true,
      showInvisibleCharacters: true,
      maxTextSizeMb: 12,
      maxImageSizeMb: 48,
    };

    let holdReset: (() => void) | null = null;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return structuredClone(optionsState);
      if (name === 'settings_section_reset') {
        const { section } = args as { section: string };
        if (holdReset) {
          await new Promise<void>((resolve) => { holdReset = resolve; });
        }
        if (section === 'clipboardBehavior') {
          optionsState = {
            ...optionsState,
            pasteAsPlainText: false,
            leftClickAction: 'clickPaste',
            middleClickAction: 'none',
            hoverPreviewEnabled: false,
            hoverPreviewDelayMs: 1000,
            linkPreviewEnabled: true,
            promoteOnPaste: true,
            deleteConfirmPolicy: 'marked',
            keepSearchOnHide: false,
            keepFilterOnHide: false,
            quickPasteSlotCount: 9,
            soundFeedbackEnabled: false,
            showInvisibleCharacters: false,
          };
        }
        return baseInvoke(name, args);
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));

    const captureSection = screen.getByRole('region', { name: 'Clipboard Recording' });
    const behaviorSection = screen.getByRole('region', { name: 'Display & Behavior' });
    expect(within(captureSection).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();

    const maxTextInput = await within(captureSection).findByRole<HTMLInputElement>('textbox', { name: 'Max Text Capture Size' });
    const imageHeightInput = within(behaviorSection).getByRole<HTMLInputElement>('textbox', { name: 'Image Height' });
    const delayInput = within(behaviorSection).getByRole<HTMLInputElement>('textbox', { name: 'Preview Delay' });
    expect(maxTextInput.value).toBe('12');
    expect(imageHeightInput.value).toBe('140');
    expect(delayInput.value).toBe('350');

    const behaviorResetBtn = within(behaviorSection).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    expect(behaviorResetBtn.disabled).toBe(false);

    // Keyboard Tab trap + Enter on Cancel restores focus without resetting.
    behaviorResetBtn.focus();
    fireEvent.click(behaviorResetBtn);
    const dialog = await screen.findByRole('alertdialog', { name: 'Restore defaults for Display & Behavior?' });
    const confirmBtn = within(dialog).getByRole('button', { name: 'Restore' });
    const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });
    expect(document.activeElement).toBe(confirmBtn);
    await user.tab();
    expect(document.activeElement).toBe(cancelBtn);
    await user.tab();
    expect(document.activeElement).toBe(confirmBtn);
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(cancelBtn);
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('settings_section_reset')).toHaveLength(0);
    expect(document.activeElement).toBe(behaviorResetBtn);

    // Edit Image Height + Preview Delay drafts, confirm with loading beam in-flight, and verify Esc does not dismiss while loading.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      fireEvent.change(imageHeightInput, { target: { value: '180' } });
      fireEvent.change(delayInput, { target: { value: '900' } });
      holdReset = () => {};
      fireEvent.click(behaviorResetBtn);
      const behaviorDialog = await screen.findByRole('alertdialog', { name: 'Restore defaults for Display & Behavior?' });
      fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
      await waitFor(() => expect(calls('settings_section_reset')).toHaveLength(1));
      expect(within(behaviorDialog).getByRole('progressbar')).toBeTruthy();
      fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
      expect(screen.getByRole('alertdialog')).toBeTruthy();
      const release = holdReset!;
      holdReset = null;
      await act(async () => { release(); });
      await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
      await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
      expect(calls('records_image_height_set')).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }

    await waitFor(() => expect(imageHeightInput.value).toBe('64'));
    expect(delayInput.value).toBe('1000');
    expect(delayInput.disabled).toBe(true);
    expect(within(behaviorSection).getByRole<HTMLInputElement>('textbox', { name: 'Quick-Paste Numeric Slots' }).value).toBe('9');
    expect(within(behaviorSection).getByRole('button', { name: 'Automatic Paste Format: Keep Original Formatting' })).toBeTruthy();
    expect(within(behaviorSection).getByRole('button', { name: 'Left Click: Click to paste' })).toBeTruthy();
    expect(within(behaviorSection).getByRole('button', { name: 'Middle Click: None' })).toBeTruthy();
    expect(within(behaviorSection).getByRole('button', { name: 'Delete Confirmation: Pinned and bookmarked only' })).toBeTruthy();
    expect(within(behaviorSection).getByRole<HTMLInputElement>('checkbox', { name: 'Promote pasted item to top' }).checked).toBe(true);
    expect(within(behaviorSection).getByRole<HTMLInputElement>('checkbox', { name: 'Keep search query on hide' }).checked).toBe(false);
    expect(within(behaviorSection).getByRole<HTMLInputElement>('checkbox', { name: 'Keep active filter on hide' }).checked).toBe(false);
    expect(within(behaviorSection).getByRole<HTMLInputElement>('checkbox', { name: 'Copy and paste sound feedback' }).checked).toBe(false);
    expect(within(behaviorSection).getByRole<HTMLInputElement>('checkbox', { name: 'Show invisible characters' }).checked).toBe(false);
    expect(within(behaviorSection).getByRole<HTMLInputElement>('checkbox', { name: 'Link Previews' }).checked).toBe(true);

    // Once all behavior fields match defaults, Restore Defaults becomes disabled; typing a non-default draft re-enables it.
    await waitFor(() => expect(behaviorResetBtn.disabled).toBe(true));
    fireEvent.change(imageHeightInput, { target: { value: '96' } });
    expect(behaviorResetBtn.disabled).toBe(false);
    fireEvent.change(imageHeightInput, { target: { value: '64' } });
    expect(behaviorResetBtn.disabled).toBe(true);

    // Capture settings and privacy ignore lists remained completely untouched.
    expect(maxTextInput.value).toBe('12');
    expect(optionsState.excludedApps).toHaveLength(1);
    expect(optionsState.ignoredPasteboardTypes).toEqual(['com.custom.rule']);
    expect(optionsState.ignoredRegexps).toEqual(['^secret-']);
  });

  it('implements single-dialog preview safety flow and default-state disabling for storageRetention reset across default, count=0, and count>0 policies', async () => {
    const user = userEvent.setup();
    let policy: { limit: number; maxAgeDays?: number; maxStorageMb?: number; autoCleanupIntervalHours: number } = {
      limit: 500,
      autoCleanupIntervalHours: 1,
    };
    let previewCount = 0;

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return {
          bytes: 4000,
          ...policy,
          breakdown: defaultBreakdown,
        };
      }
      if (name === 'records_cleanup_preview') {
        return { count: previewCount, token: 'e'.repeat(64) };
      }
      if (name === 'settings_section_reset') {
        const { section } = args as { section: string; cleanupToken?: string };
        if (section === 'storageRetention') {
          policy = { limit: 500, autoCleanupIntervalHours: 1 };
        }
        return baseInvoke(name, args);
      }
      return baseInvoke(name, args);
    });

    // Case 0: When policy and quit toggles are already at defaults, Restore Defaults is disabled until modified.
    bridge.snapshot.clipboardControls.clearOnQuit = false;
    bridge.snapshot.clipboardControls.clearSystemClipboardOnHistoryClear = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retentionSection = await screen.findByRole('region', { name: 'Retention & Cleanup' });
    const limitInput = await within(retentionSection).findByDisplayValue<HTMLInputElement>('500');
    const resetBtn = within(retentionSection).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    expect(resetBtn.disabled).toBe(true);

    // Typing a dirty draft re-enables Restore Defaults; reverting to default disables it again.
    fireEvent.change(limitInput, { target: { value: '800' } });
    expect(resetBtn.disabled).toBe(false);
    fireEvent.keyDown(limitInput, { key: 'Escape', code: 'Escape' });
    expect(resetBtn.disabled).toBe(true);

    // Non-eligible Storage sections never expose Restore Defaults.
    expect(within(screen.getByRole('region', { name: 'Storage Usage' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Backup & Migration' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Locations & Logs' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();

    // Case 1: Policy matches defaults but quit toggles are enabled -> button enabled, opens standard dialog directly without preview.
    bridge.snapshot.clipboardControls.clearOnQuit = true;
    bridge.snapshot.clipboardControls.clearSystemClipboardOnHistoryClear = true;
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    await waitFor(() => expect(resetBtn.disabled).toBe(false));
    resetBtn.focus();
    fireEvent.click(resetBtn);
    await screen.findByRole('alertdialog', { name: 'Restore defaults for Retention & Cleanup?' });
    expect(calls('records_cleanup_preview')).toHaveLength(0);
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1);
    await user.keyboard('{Enter}');
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('settings_section_reset').at(-1)?.[1]).toEqual({ section: 'storageRetention' });
    expect(bridge.snapshot.clipboardControls.clearOnQuit).toBe(false);
    expect(bridge.snapshot.clipboardControls.clearSystemClipboardOnHistoryClear).toBe(false);
    await waitFor(() => expect(resetBtn.disabled).toBe(true));

    // Case 2: Policy differs from defaults and preview count === 0 -> single section-reset dialog resets both policy and quit toggles atomically.
    policy = { limit: 200, maxAgeDays: 14, autoCleanupIntervalHours: 4 };
    previewCount = 0;
    bridge.snapshot.clipboardControls.clearOnQuit = true;
    bridge.snapshot.clipboardControls.clearSystemClipboardOnHistoryClear = true;
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retention2 = await screen.findByRole('region', { name: 'Retention & Cleanup' });
    await within(retention2).findByDisplayValue('200');
    const resetBtn2 = within(retention2).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    expect(resetBtn2.disabled).toBe(false);
    resetBtn2.focus();
    fireEvent.click(resetBtn2);
    const zeroCountDialog = await screen.findByRole('alertdialog', { name: 'Restore defaults for Retention & Cleanup?' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({ policy: { limit: 500, autoCleanupIntervalHours: 1 } });
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1);
    fireEvent.click(within(zeroCountDialog).getByRole('button', { name: 'Restore' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('settings_section_reset').at(-1)?.[1]).toEqual({ section: 'storageRetention' });
    expect(policy).toEqual({ limit: 500, autoCleanupIntervalHours: 1 });
    expect(bridge.snapshot.clipboardControls.clearOnQuit).toBe(false);
    expect(bridge.snapshot.clipboardControls.clearSystemClipboardOnHistoryClear).toBe(false);
    expect(within(retention2).getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' }).value).toBe('0');
    expect(within(retention2).getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' }).value).toBe('500');
    await waitFor(() => expect(resetBtn2.disabled).toBe(true));

    // Case 3: Policy differs from defaults and preview count > 0 -> single cleanup confirmation dialog; Cancel preserves all, Confirm resets all with cleanupToken.
    policy = { limit: 100, maxAgeDays: 7, autoCleanupIntervalHours: 6 };
    previewCount = 3;
    bridge.snapshot.clipboardControls.clearOnQuit = true;
    bridge.snapshot.clipboardControls.clearSystemClipboardOnHistoryClear = true;
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retention3 = await screen.findByRole('region', { name: 'Retention & Cleanup' });
    await within(retention3).findByDisplayValue('100');
    const resetBtn3 = within(retention3).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    expect(resetBtn3.disabled).toBe(false);

    const resetsBeforeCancel = calls('settings_section_reset').length;
    resetBtn3.focus();
    fireEvent.click(resetBtn3);
    const cleanupDialogCancel = await screen.findByRole('alertdialog', { name: 'Restore defaults for Retention & Cleanup?' });
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1);
    expect(cleanupDialogCancel.textContent).toContain('permanently removes 3 unprotected items');
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(document.activeElement).toBe(resetBtn3);
    // Cancel leaves BOTH policy and quit toggles untouched.
    expect(calls('settings_section_reset')).toHaveLength(resetsBeforeCancel);
    expect(policy).toEqual({ limit: 100, maxAgeDays: 7, autoCleanupIntervalHours: 6 });
    expect(bridge.snapshot.clipboardControls.clearOnQuit).toBe(true);
    expect(bridge.snapshot.clipboardControls.clearSystemClipboardOnHistoryClear).toBe(true);

    // Confirming passes cleanupToken and resets both policy and quit toggles atomically.
    fireEvent.click(resetBtn3);
    const cleanupDialogConfirm = await screen.findByRole('alertdialog', { name: 'Restore defaults for Retention & Cleanup?' });
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1);
    fireEvent.click(within(cleanupDialogConfirm).getByRole('button', { name: /Restore/ }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('settings_section_reset').at(-1)?.[1]).toEqual({
      section: 'storageRetention',
      cleanupToken: 'e'.repeat(64),
    });
    expect(policy).toEqual({ limit: 500, autoCleanupIntervalHours: 1 });
    expect(bridge.snapshot.clipboardControls.clearOnQuit).toBe(false);
    expect(bridge.snapshot.clipboardControls.clearSystemClipboardOnHistoryClear).toBe(false);
    await waitFor(() => expect(resetBtn3.disabled).toBe(true));
  });
});
